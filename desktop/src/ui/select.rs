//! Selecting text in a conversation. A selection is two spots in the text, each named by where its piece of text stands
//! and an offset in it, so it holds while rows scroll out of the window or a reply grows. What is painted tells where
//! the pointer is; what is copied is read from the conversation.
mod copy;
mod menu;
#[cfg(test)]
mod tests;
mod words;

use super::*;
use basalt_desktop::file_links::{FileRef, Named};
pub(super) use copy::{Form, Piece};
use std::{
    cell::{Ref, RefCell},
    cmp::Ordering,
    ops::Range,
};
use unicode_segmentation::UnicodeSegmentation;
pub(super) use words::{Link, Words};

actions!(basalt_text, [CopyMarkdown]);

pub(super) fn bindings(cx: &mut App) {
    // wherever the focus is: a field takes its own copy first
    cx.bind_keys([
        KeyBinding::new(input::primary!("c"), input::Copy, None),
        KeyBinding::new(input::primary!("shift-c"), CopyMarkdown, None),
        KeyBinding::new(input::primary!("a"), input::SelectAll, Some(CONTEXT)),
    ]);
}
pub(super) const CONTEXT: &str = "BasaltText";

/// Where a piece of text stands: the numbers of the parts it lies in, from the outside in. They order as the text reads.
pub(super) type Key = Rc<[u32]>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Spot {
    key: Key,
    offset: usize,
}

/// A piece of text as it was painted last.
struct Hit {
    key: Key,
    /// Where the painted text starts in the whole piece.
    base: usize,
    text: SharedString,
    layout: TextLayout,
    /// What of it shows.
    bounds: Bounds<Pixels>,
}

impl Hit {
    fn spot(&self, offset: usize) -> Spot {
        Spot { key: self.key.clone(), offset: self.base + self.text.floor_char_boundary(offset) }
    }
    fn holds(&self, spot: &Spot) -> bool {
        self.key == spot.key && (self.base..=self.base + self.text.len()).contains(&spot.offset)
    }
}

#[derive(Default)]
struct Selection {
    /// Where it began and where it ends now; the same spot after a plain click.
    ends: Option<(Spot, Spot)>,
    /// The word or line a double or triple click took, and which of them.
    unit: Option<(Spot, Spot, usize)>,
    /// Where the pointer is while its button is down.
    pointer: Option<Point<Pixels>>,
    /// The exact character that was pressed, for links.
    pressed: Option<Spot>,
    /// Where steps from row to row keep to.
    column: Option<Pixels>,
    hits: Vec<Hit>,
    /// What is read for a copy while it is made.
    pieces: Option<Vec<Piece>>,
}

/// The selection of one conversation, and the files of its project that the text may name.
#[derive(Clone)]
pub(super) struct Selecting {
    selection: Rc<RefCell<Selection>>,
    pub(super) focus: FocusHandle,
    files: Option<Files>,
}
#[derive(Clone)]
struct Files {
    named: Rc<RefCell<Named>>,
    desktop: WeakEntity<Desktop>,
}

/// The place of a piece of text in its conversation.
#[derive(Clone)]
pub(super) struct Place {
    of: Selecting,
    key: Vec<u32>,
}

impl Place {
    pub(super) fn at(&self, part: usize) -> Self {
        let mut key = self.key.clone();
        key.push(part as u32);
        Self { of: self.of.clone(), key }
    }
    /// Says what is copied for this place. Every piece of text that can be selected does, where it is built.
    pub(super) fn holds(&self, text: impl FnOnce() -> (SharedString, Form)) {
        if let Some(pieces) = &mut self.of.selection.borrow_mut().pieces {
            let (text, form) = text();
            pieces.push(Piece { key: self.key.as_slice().into(), text, form });
        }
    }
    /// What a click on the name of a file does, if the project has that file.
    pub(super) fn file(&self, to: &FileRef) -> Option<Link> {
        let files = self.of.files.clone()?;
        let path = files.named.borrow_mut().find(&to.path)?;
        let line = to.line;
        Some(Rc::new(move |w, cx| {
            let _ = files.desktop.update(cx, |ui, cx| {
                ui.s.open_file_at(path.clone(), line);
                ui.sync(w, cx);
            });
        }))
    }
    /// Whether what stands here is read to be copied, all of it, and not drawn.
    pub(super) fn copying(&self) -> bool {
        self.of.selection.borrow().pieces.is_some()
    }
}

impl Selecting {
    pub(super) fn new(cx: &App) -> Self {
        Self { selection: Default::default(), focus: cx.focus_handle(), files: None }
    }
    pub(super) fn with_files(mut self, s: &State, cx: &Cx) -> Self {
        self.files = Some(Files { named: s.project.named.clone(), desktop: cx.weak_entity() });
        self
    }
    pub(super) fn place(&self, row: usize) -> Place {
        Place { of: self.clone(), key: vec![row as u32] }
    }
    /// A frame is being built: the text it paints reports where it is.
    pub(super) fn begin(&self) {
        self.selection.borrow_mut().hits.clear();
    }
    pub(super) fn clear(&self) {
        let mut s = self.selection.borrow_mut();
        (s.ends, s.unit, s.pointer, s.pressed) = (None, None, None, None);
    }
    /// Whether the button is down, after a press in this conversation.
    fn pressed(&self) -> bool {
        self.selection.borrow().pointer.is_some()
    }
    pub(super) fn dragging(&self) -> bool {
        self.pressed() && !self.is_empty()
    }
    /// The first and the last spot, if anything lies between them.
    fn range(&self) -> Option<(Spot, Spot)> {
        let s = self.selection.borrow();
        let (a, b) = s.ends.as_ref()?;
        match a.cmp(b) {
            Ordering::Less => Some((a.clone(), b.clone())),
            Ordering::Equal => None,
            Ordering::Greater => Some((b.clone(), a.clone())),
        }
    }
    pub(super) fn is_empty(&self) -> bool {
        self.range().is_none()
    }
    /// Drops a selection that reaches past the turns a conversation still has.
    pub(super) fn keep_turns(&self, turns: usize) {
        let past = |spot: &Spot| spot.key.first().is_some_and(|row| *row != u32::MAX && *row as usize >= turns);
        if self.range().is_some_and(|(_, last)| past(&last)) {
            self.clear();
        }
    }
    pub(super) fn select_all(&self) {
        let mut s = self.selection.borrow_mut();
        s.ends = Some((Spot { key: [].into(), offset: 0 }, Spot { key: [u32::MAX].into(), offset: 0 }));
        s.unit = None;
    }

    /// The painted text nearest to a point, by row and then sideways.
    fn nearest(&self, at: Point<Pixels>) -> Option<Ref<'_, Hit>> {
        let apart = |v: Pixels, a: Pixels, b: Pixels| (a - v).max(v - b).max(px(0.));
        let distance = |hit: &Hit| {
            let b = hit.bounds;
            (apart(at.y, b.top(), b.bottom()), apart(at.x, b.left(), b.right()))
        };
        Ref::filter_map(self.selection.borrow(), |s| {
            s.hits.iter().min_by(|a, b| distance(a).partial_cmp(&distance(b)).unwrap_or(Ordering::Equal))
        })
        .ok()
    }
    fn spot_at(&self, at: Point<Pixels>) -> Option<Spot> {
        let hit = self.nearest(at)?;
        let at = point(at.x, at.y.clamp(hit.bounds.top(), (hit.bounds.bottom() - px(1.)).max(hit.bounds.top())));
        Some(hit.spot(words::index_at(&hit.layout, at)))
    }
    fn unit_at(&self, at: Point<Pixels>, clicks: usize) -> Option<(Spot, Spot)> {
        let spot = self.spot_at(at)?;
        // beside the text of a row, not above or below all of it
        let hit = self.nearest(at).filter(|hit| (hit.bounds.top()..=hit.bounds.bottom()).contains(&at.y))?;
        let inside = hit.layout.index_for_position(at).unwrap_or(spot.offset - hit.base);
        let range = unit(&hit.text, inside, clicks);
        Some((hit.spot(range.start), hit.spot(range.end)))
    }

    /// The button goes down. Another click on the same place takes the word, then the line; with Shift the end of the
    /// selection moves there.
    pub(super) fn press(&self, e: &MouseDownEvent) {
        let Some(at) = self.spot_at(e.position) else { return self.clear() };
        let unit = (e.click_count > 1).then(|| self.unit_at(e.position, e.click_count)).flatten();
        let pressed = self.nearest(e.position).and_then(|hit| {
            let inside = hit.layout.index_for_position(e.position).ok()?;
            hit.bounds.contains(&e.position).then(|| hit.spot(inside))
        });
        let mut s = self.selection.borrow_mut();
        s.column = None;
        s.pointer = Some(e.position);
        s.pressed = pressed;
        s.ends = Some(match (&unit, s.ends.take()) {
            (Some((start, end)), _) => (start.clone(), end.clone()),
            (None, Some((anchor, _))) if e.modifiers.shift => (anchor, at),
            _ => (at.clone(), at),
        });
        s.unit = unit.map(|(start, end)| (start, end, e.click_count));
    }
    fn take_word(&self, at: Point<Pixels>) {
        let on_text = self.nearest(at).is_some_and(|hit| hit.bounds.contains(&at));
        if let Some((start, end)) = on_text.then(|| self.unit_at(at, 2)).flatten() {
            self.selection.borrow_mut().ends = Some((start, end));
        }
    }
    /// The pointer moves with the button down.
    pub(super) fn drag(&self, to: Point<Pixels>, view: Bounds<Pixels>) {
        let to = point(to.x, to.y.clamp(view.top(), view.bottom()));
        let Some(at) = self.spot_at(to) else { return };
        let unit = self.selection.borrow().unit.clone();
        let next = match unit {
            // whole words or lines, the first one always among them
            Some((start, end, clicks)) => {
                let (low, high) = self.unit_at(to, clicks).unwrap_or((at.clone(), at.clone()));
                if at < start { (end, low) } else { (start, high.max(end)) }
            }
            None => {
                let Some((anchor, _)) = self.selection.borrow().ends.clone() else { return };
                (anchor, at)
            }
        };
        self.selection.borrow_mut().ends = Some(next);
    }
    pub(super) fn point_to(&self, at: Point<Pixels>) {
        self.selection.borrow_mut().pointer = Some(at);
    }
    pub(super) fn pointer(&self) -> Option<Point<Pixels>> {
        self.selection.borrow().pointer
    }
    pub(super) fn release(&self) {
        self.selection.borrow_mut().pointer = None;
    }

    /// Moves the end of the selection by a key. Returns where it went, in the window.
    pub(super) fn step(&self, step: Step) -> Option<Bounds<Pixels>> {
        let (anchor, head) = self.selection.borrow().ends.clone()?;
        let next = {
            let s = self.selection.borrow();
            let i = s.hits.iter().position(|hit| hit.holds(&head))?;
            s.stepped(i, &head, step)
        };
        let mut column = None;
        let next = next.unwrap_or_else(|| {
            let caret = self.caret(&head).unwrap_or_default();
            let x = *column.insert(self.selection.borrow().column.unwrap_or(caret.left()));
            let y = if step == Step::Up { caret.top() - px(8.) } else { caret.bottom() + px(8.) };
            self.spot_beyond(point(x, y), &head, step == Step::Down).unwrap_or(head)
        });
        let mut s = self.selection.borrow_mut();
        s.ends = Some((anchor, next.clone()));
        s.column = column;
        drop(s);
        self.caret(&next)
    }
    /// The nearest spot to a point that lies after `from`, or before it.
    fn spot_beyond(&self, at: Point<Pixels>, from: &Spot, after: bool) -> Option<Spot> {
        let mut at = at;
        for _ in 0..40 {
            let spot = self.spot_at(at)?;
            if (after && spot > *from) || (!after && spot < *from) {
                return Some(spot);
            }
            at.y += if after { px(8.) } else { px(-8.) };
        }
        None
    }
    fn caret(&self, spot: &Spot) -> Option<Bounds<Pixels>> {
        let s = self.selection.borrow();
        let hit = s.hits.iter().find(|hit| hit.holds(spot))?;
        let origin = hit.layout.position_for_index(spot.offset - hit.base)?;
        Some(Bounds::new(origin, size(px(1.), hit.layout.line_height())))
    }

    /// Runs `read`, in which the pieces of text say what they hold, and joins what is selected of them.
    pub(super) fn copied(&self, markdown: bool, read: impl FnOnce(Range<usize>)) -> Option<String> {
        let (first, last) = self.range()?;
        let row = |spot: &Spot| spot.key.first().map_or(0, |row| *row as usize);
        self.selection.borrow_mut().pieces = Some(vec![]);
        read(row(&first)..row(&last).saturating_add(1));
        let pieces = self.selection.borrow_mut().pieces.take()?;
        let text = copy::join(pieces, &first, &last, markdown);
        (!text.is_empty()).then_some(text)
    }
}

/// What a key does to the end of a selection.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
}

impl Selection {
    /// The spot one step from `head`, which the hit `i` holds, for steps along the text; the next or the last piece on
    /// screen when it ends there. `None` for steps between rows.
    fn stepped(&self, i: usize, head: &Spot, step: Step) -> Option<Spot> {
        let hit = &self.hits[i];
        let at = head.offset - hit.base;
        let (before, after) = hit.text.split_at(at.min(hit.text.len()));
        let beside = |forward: bool| {
            let others = self.hits.iter().filter(|h| (&h.key, h.base) != (&hit.key, hit.base));
            if forward {
                let next = others.filter(|h| (&h.key, h.base) > (&hit.key, hit.base));
                next.min_by_key(|h| (h.key.clone(), h.base)).map(|h| h.spot(0))
            } else {
                let last = others.filter(|h| (&h.key, h.base) < (&hit.key, hit.base));
                last.max_by_key(|h| (h.key.clone(), h.base)).map(|h| h.spot(h.text.len()))
            }
        };
        let stay = || head.clone();
        Some(match step {
            Step::Up | Step::Down => return None,
            Step::Left => match before.graphemes(true).next_back() {
                Some(g) => hit.spot(at - g.len()),
                None => beside(false).unwrap_or_else(stay),
            },
            Step::Right => match after.graphemes(true).next() {
                Some(g) => hit.spot(at + g.len()),
                None => beside(true).unwrap_or_else(stay),
            },
            Step::WordLeft => match before.unicode_word_indices().next_back() {
                Some((start, _)) => hit.spot(start),
                None if at > 0 => hit.spot(0),
                None => beside(false).unwrap_or_else(stay),
            },
            Step::WordRight => match after.unicode_word_indices().next() {
                Some((start, word)) => hit.spot(at + start + word.len()),
                None if !after.is_empty() => hit.spot(hit.text.len()),
                None => beside(true).unwrap_or_else(stay),
            },
        })
    }
}

/// The word (two clicks) or line (three) of `text` around an offset.
fn unit(text: &str, at: usize, clicks: usize) -> Range<usize> {
    let at = text.floor_char_boundary(at);
    if clicks == 2 {
        let last = text.char_indices().next_back().map_or(0, |(i, _)| i);
        let at = at.min(last);
        return text
            .split_word_bound_indices()
            .find(|(start, word)| at < start + word.len())
            .map_or(at..at, |(start, word)| start..start + word.len());
    }
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    start..text[at..].find('\n').map_or(text.len(), |i| at + i)
}

impl Desktop {
    /// Takes the pointer and the keys for the selection of a conversation, wherever the pointer goes with its button
    /// down.
    pub(super) fn select_events(&self, salty: bool, cx: &Cx) -> impl IntoElement + use<> {
        let of = self.selecting[usize::from(salty)].clone();
        let moved = cx.listener(move |ui: &mut Desktop, e: &MouseMoveEvent, w, cx| ui.select_to(salty, e, w, cx));
        let area = self.transcripts[usize::from(salty)].clone();
        let elsewhere = cx.listener(move |ui: &mut Desktop, _: &MouseDownEvent, _, cx| {
            // the menu of the selection acts on it
            if ui.s.modal.is_none() && !ui.selecting[usize::from(salty)].is_empty() {
                ui.selecting[usize::from(salty)].clear();
                cx.notify();
            }
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                // drawn after all text, which has said by now which files it names
                if let Some(files) = of.files.clone().filter(|files| files.named.borrow().wants()) {
                    cx.defer(move |cx| {
                        let _ = files.desktop.update(cx, |ui, _| {
                            ui.s.ask_named();
                            ui.send_requests();
                        });
                    });
                }
                let held = of.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture && held.pressed() {
                        moved(e, w, cx);
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        of.release();
                    }
                });
                window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && !area.bounds().contains(&e.position)
                    {
                        elsewhere(e, w, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
    pub(super) fn select_press(&mut self, salty: bool, e: &MouseDownEvent, w: &mut Window, cx: &mut Cx) {
        let of = &self.selecting[usize::from(salty)];
        of.press(e);
        // the pane takes the focus when something is selected, not for a click
        w.prevent_default();
        if !of.is_empty() {
            of.focus.focus(w, cx);
        }
        cx.notify();
    }
    fn select_to(&mut self, salty: bool, e: &MouseMoveEvent, w: &mut Window, cx: &mut Cx) {
        let of = &self.selecting[usize::from(salty)];
        if e.pressed_button != Some(MouseButton::Left) {
            // released where no event told of it
            return of.release();
        }
        let view = self.transcripts[usize::from(salty)].bounds();
        let was_empty = of.is_empty();
        of.point_to(e.position);
        of.drag(e.position, view);
        if was_empty && !of.is_empty() {
            of.focus.focus(w, cx);
        }
        if past(e.position, view) != px(0.) && !self.select_scrolls {
            self.select_scrolls = true;
            cx.on_next_frame(w, move |ui, w, cx| ui.select_scroll(salty, w, cx));
        }
        cx.notify();
    }
    /// Scrolls while the pointer is held above or below the conversation, a step in every frame.
    fn select_scroll(&mut self, salty: bool, w: &mut Window, cx: &mut Cx) {
        self.select_scrolls = false;
        let of = &self.selecting[usize::from(salty)];
        let handle = &self.transcripts[usize::from(salty)];
        let Some(at) = of.pointer() else { return };
        let view = handle.bounds();
        of.drag(at, view);
        let by = past(at, view).clamp(px(-60.), px(60.)) * 0.4;
        if by == px(0.) {
            return;
        }
        let old = handle.offset();
        handle.set_offset(point(old.x, (old.y - by).clamp(-handle.max_offset().y, px(0.))));
        self.select_scrolls = true;
        cx.on_next_frame(w, move |ui, w, cx| ui.select_scroll(salty, w, cx));
        cx.notify();
    }
    /// The keys of a conversation that has the focus, which is after something in it was selected.
    pub(super) fn select_key(&mut self, salty: bool, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        // a field in the conversation has its own keys
        if self.s.modal.is_some() || !self.selecting[usize::from(salty)].focus.is_focused(w) {
            return;
        }
        let (k, m) = (&e.keystroke, e.keystroke.modifiers);
        let of = self.selecting[usize::from(salty)].clone();
        let word = if cfg!(target_os = "macos") { m.alt } else { m.control };
        let step = match k.key.as_str() {
            "escape" if !of.is_empty() => {
                of.clear();
                self.s.focus = Some(if salty { "salty" } else { "message" });
                cx.stop_propagation();
                return self.sync(w, cx);
            }
            "left" if word => Step::WordLeft,
            "right" if word => Step::WordRight,
            "left" => Step::Left,
            "right" => Step::Right,
            "up" => Step::Up,
            "down" => Step::Down,
            _ => {
                // what is typed next belongs to the message
                let typed = k.key_char.as_deref().filter(|t| !t.chars().any(char::is_control));
                if let Some(typed) = typed.filter(|_| !m.control && !m.platform) {
                    let field = if salty { "salty" } else { "message" };
                    let text = format!("{}{typed}", self.s.field(field));
                    self.s.fields.insert(field, text);
                    self.s.focus = Some(field);
                    cx.stop_propagation();
                    self.sync(w, cx);
                }
                return;
            }
        };
        if !m.shift {
            return;
        }
        cx.stop_propagation();
        if let Some(caret) = of.step(step) {
            let handle = &self.transcripts[usize::from(salty)];
            let view = handle.bounds();
            let by = (view.top() - caret.top()).max(px(0.)) - (caret.bottom() - view.bottom()).max(px(0.));
            handle.set_offset(handle.offset() + point(px(0.), by));
        }
        cx.notify();
    }
    /// What is selected in the conversation that shows, as plain text or as Markdown.
    pub(super) fn selected_text(&self, markdown: bool, cx: &Cx) -> Option<String> {
        let salty = [false, true].into_iter().find(|salty| !self.selecting[usize::from(*salty)].is_empty())?;
        self.selecting[usize::from(salty)].copied(markdown, |turns| {
            for range in replies::groups(&self.s.on_screen(salty).turns) {
                if range.start < turns.end && range.end > turns.start {
                    drop(self.transcript_row(salty, range, 704., cx));
                }
            }
        })
    }
    pub(super) fn copy_selected(&mut self, markdown: bool, cx: &mut Cx) {
        if let Some(text) = self.selected_text(markdown, cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

/// A `label` whose text can be selected.
pub(super) fn selectable(place: &Place, s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    let s = s.into();
    place.holds(|| (s.clone(), Form::Plain));
    tally("labels", 1);
    div().text_size(px(size)).line_height(px(size * 1.5)).text_color(rgb(color)).child(Words::new(place, 0, s))
}

/// How far a point is below a box, negative above it.
fn past(at: Point<Pixels>, view: Bounds<Pixels>) -> Pixels {
    if at.y < view.top() { at.y - view.top() } else { (at.y - view.bottom()).max(px(0.)) }
}
