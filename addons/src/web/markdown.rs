//! HTML as Markdown for a model: the words, headings, lists, code, tables and links of a page, without its menus and
//! scripts. It takes any HTML, also broken one.
use std::collections::HashSet;

use reqwest::Url;

/// What holds no words of the page itself.
const LEFT_OUT: [&str; 13] = [
    "script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "button", "select", "object",
    "canvas", "dialog",
];
/// What holds text and no tags.
const RAW: [&str; 4] = ["script", "style", "title", "textarea"];
/// A main part shorter than this is not all there is to read.
const ENOUGH: usize = 200;

enum Token<'a> {
    Open { name: String, attributes: &'a str },
    Close(String),
    Text(&'a str),
}

/// The tokens of a page, with where each ends.
#[derive(Clone)]
struct Tokens<'a> {
    html: &'a str,
    at: usize,
    raw: Option<&'static str>,
}

fn find(text: &str, what: &str) -> Option<usize> {
    let (text, what) = (text.as_bytes(), what.as_bytes());
    text.windows(what.len()).position(|w| w.eq_ignore_ascii_case(what))
}

/// Where a tag ends that begins at the start of `text`: at the first `>` outside quotes.
fn tag_end(text: &str) -> Option<usize> {
    let (mut quote, mut value) = (None, false);
    for (i, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') if value => quote = Some(b),
            (None, b'>') => return Some(i),
            _ => {}
        }
        value = b == b'=' || (value && b.is_ascii_whitespace());
    }
    None
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        let html = self.html;
        loop {
            let rest = &html[self.at..];
            if rest.is_empty() {
                return None;
            }
            if let Some(name) = self.raw.take() {
                let end = find(rest, &format!("</{name}")).unwrap_or(rest.len());
                self.at += end;
                if end > 0 {
                    return Some(Token::Text(&rest[..end]));
                }
                continue;
            }
            let after = rest.as_bytes().get(1).copied().unwrap_or(b' ');
            if let Some(comment) = rest.strip_prefix("<!--") {
                self.at += comment.find("-->").map_or(rest.len(), |n| n + 7);
                continue;
            }
            if rest.starts_with('<') && matches!(after, b'!' | b'?') {
                self.at += rest.find('>').map_or(rest.len(), |n| n + 1);
                continue;
            }
            let closes = rest.starts_with("</");
            if closes || (rest.starts_with('<') && after.is_ascii_alphabetic()) {
                let Some(end) = tag_end(rest) else {
                    self.at = html.len();
                    return None;
                };
                self.at += end + 1;
                let inside = &rest[if closes { 2 } else { 1 }..end.max(if closes { 2 } else { 1 })];
                let stop = |c: char| c.is_whitespace() || c == '/';
                let (name, attributes) = inside.split_at(inside.find(stop).unwrap_or(inside.len()));
                let name = name.to_ascii_lowercase();
                if closes {
                    return Some(Token::Close(name));
                }
                self.raw = RAW.into_iter().find(|r| *r == name);
                return Some(Token::Open { name, attributes });
            }
            // a `<` that begins no tag is a word
            let first = rest.chars().next().map_or(0, char::len_utf8);
            let end = rest[first..].find('<').map_or(rest.len(), |n| n + first);
            self.at += end;
            return Some(Token::Text(&rest[..end]));
        }
    }
}

impl Tokens<'_> {
    /// Go past the end of the element `name` that was just opened. False when it has none.
    fn leave_out(&mut self, name: &str) -> bool {
        let (mut ahead, mut depth) = (self.clone(), 1);
        while let Some(token) = ahead.next() {
            match token {
                Token::Open { name: n, .. } if n == name => depth += 1,
                Token::Close(n) if n == name => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                *self = ahead;
                return true;
            }
        }
        false
    }
}

fn attribute(all: &str, name: &str) -> Option<String> {
    let mut rest = all;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() {
            return None;
        }
        // a name may begin with any letter, even with `=`
        let first = rest.chars().next().map_or(0, char::len_utf8);
        let ends = |c: char| c.is_whitespace() || c == '=';
        let end = rest[first..].find(ends).map_or(rest.len(), |n| n + first);
        let (key, after) = rest.split_at(end);
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('=') else {
            rest = after;
            continue;
        };
        let after = after.trim_start();
        let (value, next) = match after.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            Some(q) => after[1..].split_once(q).unwrap_or((&after[1..], "")),
            None => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(decoded(value));
        }
        rest = next;
    }
}

/// Text with its character references resolved.
fn decoded(text: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '#').take(10).collect();
        let Some(c) = character(&name) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        out.push(c);
        rest = &rest[1 + name.len()..];
        rest = rest.strip_prefix(';').unwrap_or(rest);
    }
    out + rest
}

fn character(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let hex = n.strip_prefix(['x', 'X']);
        let n = hex.map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
        return char::from_u32(n).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "le" => '≤',
        "ge" => '≥',
        "ne" => '≠',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "eacute" => 'é',
        "egrave" => 'è',
        "agrave" => 'à',
        "ccedil" => 'ç',
        "ntilde" => 'ñ',
        "shy" | "zwnj" | "zwj" => '\u{200b}',
        _ => return None,
    })
}

/// A link or a piece of code that is open, and where its words began.
struct Inline {
    /// The address; None for code.
    href: Option<String>,
    from: Option<usize>,
}

#[derive(Default)]
struct Writer {
    out: String,
    /// Line ends that go before the next word.
    breaks: usize,
    space: bool,
    /// What the next word's line begins with.
    marker: String,
    /// The lists that are open, with the next number of those that count.
    lists: Vec<Option<usize>>,
    quotes: usize,
    pre: bool,
    inline: Vec<Inline>,
    /// Cells of the table row that is open.
    cells: Option<usize>,
    /// The row that names the columns is still to come.
    head: bool,
}

impl Writer {
    fn block(&mut self, breaks: usize) {
        if self.cells.is_some() {
            self.space = true;
        } else {
            self.breaks = self.breaks.max(breaks);
        }
    }

    /// Get to where the next word goes.
    fn arrive(&mut self) {
        let fresh = self.out.is_empty();
        if self.breaks > 0 || fresh {
            self.out.truncate(self.out.trim_end_matches(' ').len());
            if !fresh {
                self.out.push('\n');
                if self.breaks > 1 {
                    self.out.push_str(&">".repeat(self.quotes));
                    self.out.push('\n');
                }
            }
            self.out.push_str(&"> ".repeat(self.quotes));
        } else if self.space && !self.out.ends_with([' ', '\n']) {
            self.out.push(' ');
        }
        (self.breaks, self.space) = (0, false);
        self.out.push_str(&std::mem::take(&mut self.marker));
        let at = self.out.len();
        for i in &mut self.inline {
            i.from = i.from.or(Some(at));
        }
    }

    fn text(&mut self, text: &str) {
        let text = decoded(text).replace('\u{200b}', "");
        if self.pre {
            if !text.is_empty() {
                self.arrive();
                self.out.push_str(&text);
            }
            return;
        }
        if text.starts_with(char::is_whitespace) {
            self.space = true;
        }
        for word in text.split_whitespace() {
            self.arrive();
            self.out.push_str(word);
            self.space = true;
        }
        self.space = if text.trim().is_empty() { self.space } else { text.ends_with(char::is_whitespace) };
    }

    fn end_inline(&mut self, link: bool) {
        let Some(at) = self.inline.iter().rposition(|i| i.href.is_some() == link) else { return };
        let Inline { href, from: Some(from) } = self.inline.remove(at) else { return };
        let words = self.out[from..].trim().to_owned();
        // one around a whole part of the page stays without its address
        if words.is_empty() || words.contains('\n') {
            return;
        }
        self.out.truncate(from);
        self.out.push_str(&match href {
            Some(href) if words.starts_with('[') => format!("{words}({href})"),
            Some(href) => format!("[{words}]({href})"),
            None => format!("`{words}`"),
        });
    }

    fn end_row(&mut self) {
        let Some(cells) = self.cells.take().filter(|n| *n > 0) else { return };
        self.out.push_str(" |");
        if std::mem::take(&mut self.head) {
            self.out.push_str(&format!("\n|{}", " --- |".repeat(cells)));
        }
        self.breaks = 1;
    }

    fn open(&mut self, name: &str, attributes: &str, base: &Url) {
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block(2);
                self.marker = format!("{} ", "#".repeat(usize::from(name.as_bytes()[1] - b'0')));
            }
            "br" => self.block(1),
            "ul" | "ol" => {
                self.block(if self.lists.is_empty() { 2 } else { 1 });
                let start = attribute(attributes, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                self.lists.push((name == "ol").then_some(start));
            }
            "li" => {
                self.block(1);
                let indent = "  ".repeat(self.lists.len().saturating_sub(1));
                self.marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{indent}{}. ", *n - 1)
                    }
                    _ => format!("{indent}- "),
                };
            }
            "blockquote" => {
                self.block(2);
                self.quotes += 1;
            }
            "pre" if !self.pre => {
                self.block(2);
                self.arrive();
                self.out.push_str("```\n");
                self.pre = true;
            }
            "code" | "kbd" | "samp" if !self.pre => self.inline.push(Inline { href: None, from: None }),
            "a" => {
                // links do not hold links
                self.end_inline(true);
                let href = attribute(attributes, "href").filter(|h| !h.trim_start().starts_with('#'));
                let href = href.and_then(|h| base.join(h.trim()).ok());
                let href = href.filter(|u| matches!(u.scheme(), "http" | "https" | "mailto"));
                self.inline.extend(href.map(|u| Inline { href: Some(u.into()), from: None }));
            }
            "img" => {
                if let Some(alt) = attribute(attributes, "alt").filter(|a| !a.trim().is_empty()) {
                    self.text(&format!("[image: {}]", alt.trim()));
                }
            }
            "table" => {
                self.end_row();
                self.block(2);
                self.head = true;
            }
            "tr" => {
                self.end_row();
                self.block(1);
                self.cells = Some(0);
            }
            "td" | "th" => {
                let Some(cells) = self.cells.as_mut() else { return };
                *cells += 1;
                if *cells == 1 {
                    self.arrive();
                }
                self.out.push_str(if self.cells == Some(1) { "| " } else { " | " });
                self.space = false;
            }
            "p" | "dl" | "figure" | "details" => self.block(2),
            _ if is_block(name) => self.block(1),
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" => {
                self.marker.clear();
                self.block(2);
            }
            "ul" | "ol" => {
                self.lists.pop();
                self.marker.clear();
                self.block(if self.lists.is_empty() { 2 } else { 1 });
            }
            "blockquote" => {
                self.quotes = self.quotes.saturating_sub(1);
                self.block(2);
            }
            "pre" if self.pre => {
                self.pre = false;
                self.out.truncate(self.out.trim_end().len());
                self.out.push_str("\n```");
                self.block(2);
            }
            "code" | "kbd" | "samp" if !self.pre => self.end_inline(false),
            "a" => self.end_inline(true),
            "tr" => self.end_row(),
            "table" => {
                self.end_row();
                self.block(2);
            }
            _ if is_block(name) => self.block(1),
            _ => {}
        }
    }
}

fn is_block(name: &str) -> bool {
    const BLOCKS: [&str; 17] = [
        "div",
        "section",
        "article",
        "main",
        "header",
        "aside",
        "li",
        "dt",
        "dd",
        "form",
        "fieldset",
        "figcaption",
        "summary",
        "address",
        "hr",
        "body",
        "caption",
    ];
    BLOCKS.contains(&name)
}

fn written(html: &str, base: &Url) -> (Option<String>, String) {
    let mut tokens = Tokens { html, at: 0, raw: None };
    let (mut w, mut title, mut endless) = (Writer::default(), None, HashSet::new());
    while let Some(token) = tokens.next() {
        match token {
            Token::Text(t) => w.text(t),
            Token::Close(name) => w.close(&name),
            Token::Open { name, .. } if name == "title" => {
                if let Some(Token::Text(t)) = tokens.next() {
                    title.get_or_insert(decoded(t).split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }
            Token::Open { name, .. } if LEFT_OUT.contains(&name.as_str()) && !endless.contains(&name) => {
                // one that never ends must not take the rest of the page with it
                if !tokens.leave_out(&name) {
                    if RAW.contains(&name.as_str()) {
                        // all that follows is its code
                        break;
                    }
                    endless.insert(name);
                }
            }
            Token::Open { name, attributes } => w.open(&name, attributes, base),
        }
    }
    w.end_row();
    if w.pre {
        w.close("pre");
    }
    (title.filter(|t: &String| !t.is_empty()), w.out.trim().to_owned())
}

/// The part of the page that is its content, if it says which.
fn main_part(html: &str) -> Option<&str> {
    let mut tokens = Tokens { html, at: 0, raw: None };
    while let Some(token) = tokens.next() {
        if matches!(&token, Token::Open { name, .. } if name == "main") {
            let from = tokens.at;
            return tokens.leave_out("main").then(|| &html[from..tokens.at]);
        }
    }
    None
}

/// The title and the text of a page at `base`.
pub fn page(html: &str, base: &Url) -> (Option<String>, String) {
    let (title, all) = written(html, base);
    let main = main_part(html).map(|m| written(m, base).1).filter(|m| m.len() >= ENOUGH);
    (title, main.unwrap_or(all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str) -> String {
        page(html, &Url::parse("https://a.test/docs/x").unwrap()).1
    }

    #[test]
    fn the_parts_of_a_page_become_markdown() {
        for (html, markdown) in [
            (
                "<h2>One  &amp; <em>two</em></h2>\n<p>Some\n text<br>more</p><p></p>end",
                "## One & two\n\nSome text\nmore\n\nend",
            ),
            ("<ul><li>a<li>b<ol start=3><li>c</li><li>d</ol></ul>x", "- a\n- b\n  3. c\n  4. d\n\nx"),
            ("see <a href='../b?x=1&amp;y=2'>the <b>b</b></a>.", "see [the b](https://a.test/b?x=1&y=2)."),
            ("<a href=#top>up</a> <a href='javascript:x()'>run</a> <a href=/>", "up run"),
            ("<a href=/c><div>one</div><div>two</div></a>", "one\ntwo"),
            ("use <code>a &lt; b</code> or <code></code>", "use `a < b` or"),
            ("<pre><code class=x>if a:\n    <span>b</span>\n</code></pre>done", "```\nif a:\n    b\n```\n\ndone"),
            ("<blockquote><p>a</p><p>b</p></blockquote>c", "> a\n>\n> b\n\nc"),
            (
                "<table><tr><th>A</th><th>B</th></tr><tr><td><p>1</p></td><td>2</td></tr></table>t",
                "| A | B |\n| --- | --- |\n| 1 | 2 |\n\nt",
            ),
            ("<img src=a alt='A cat'><img src=b>", "[image: A cat]"),
        ] {
            assert_eq!(text(html), markdown, "{html}");
        }
    }

    #[test]
    fn menus_and_scripts_are_left_out() {
        let html =
            "<!doctype html><head><title> My\n page </title><style>p{}</style></head><!-- <p>no --><nav>Menu<nav>\
            x</nav></nav><script>if (a < b) '</p>'</script><p>Words</p><footer>(c)</footer>";
        let (title, words) = page(html, &Url::parse("https://a.test").unwrap());
        assert_eq!((title.as_deref(), words.as_str()), (Some("My page"), "Words"));
        let long = "word ".repeat(60);
        assert_eq!(text(&format!("<div>Ad</div><main><p>{long}</p></main><p>More")), long.trim());
        assert_eq!(text("<div>All</div><main>short</main>"), "All\nshort");
    }

    #[test]
    fn broken_pages_are_read_as_far_as_they_go() {
        for (html, words) in [
            ("<nav>a<p>b", "a\n\nb"),
            ("1 < 2 && 3 > 2 &bogus; &#x41;&#66", "1 < 2 && 3 > 2 &bogus; AB"),
            ("a<b title='x > y'>b</b></ul></td></pre>", "ab"),
            ("a <p class='", "a"),
            ("<td>a</td><li>b</blockquote>", "a\n- b"),
            ("é<ü>é</>", "é<ü>é"),
            ("<pre>a", "```\na\n```"),
            ("<script>a", ""),
        ] {
            assert_eq!(text(html), words, "{html}");
        }
        // any piece of a page is fine
        let all = "<table><tr><td>é</td><a href=\"x\">&eacute;<pre>ü</pre></a><!-- ö --></table><ul><li title='ä'>";
        for (from, _) in all.char_indices() {
            for (to, _) in all.char_indices().filter(|(to, _)| *to >= from) {
                text(&all[from..to]);
            }
        }
    }
}
