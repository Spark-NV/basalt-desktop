//! Skills: folders with a SKILL.md that tells a model how to do one kind of work. The model sees the name and the
//! description of each, and loads the whole text with the `skill` tool when a task calls for it.
//! Follows opencode's packages/core/src/skill.ts, skill/instructions.ts and tool/plugin/skill.ts.
mod find;
mod markdown;
pub mod remote;
pub mod served;

use std::path::{Path, PathBuf};

pub use find::{by_id, folders, load, Roots};

/// How many of a skill's files the model is shown.
const FILES_SHOWN: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// The name of its folder: what it is asked for by.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Some(false): only the user starts it, the model is not told of it.
    pub autoinvoke: Option<bool>,
    /// Its SKILL.md, or the one Markdown file it is.
    pub path: PathBuf,
    pub content: String,
}

impl Skill {
    pub fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new(""))
    }

    /// Whether it has a folder of its own, whose files belong to it.
    pub fn owns_folder(&self) -> bool {
        self.path.file_name().is_some_and(|n| n == find::SKILL_FILE)
    }

    /// Whether the model is told of it.
    pub fn offered(&self) -> bool {
        self.description.is_some() && self.autoinvoke != Some(false)
    }

    /// The skill as a model gets it, whether it loaded it or the user started it.
    pub fn text(&self) -> String {
        let files = if self.owns_folder() { find::files(self.folder(), FILES_SHOWN) } else { vec![] };
        let files = files.iter().map(|f| f.display().to_string());
        shown(&self.name, &self.content, &self.folder().display().to_string(), files)
    }
}

/// A skill as a model gets it: its instructions, then where its files are.
fn shown(name: &str, content: &str, folder: &str, files: impl Iterator<Item = String>) -> String {
    let files: String = files.map(|f| format!("<file>{f}</file>\n")).collect();
    format!(
        "<skill_content name=\"{name}\">\n# Skill: {name}\n\n{}\n\nBase directory for this skill: {folder}\nRelative paths in this skill (e.g., scripts/, reference/) are relative to this base directory.\nNote: file list is sampled.\n\n<skill_files>\n{files}</skill_files>\n</skill_content>",
        content.trim(),
    )
}

pub const TOOL: &str = "skill";
pub const TOOL_DESCRIPTION: &str = "Load a specialized skill's instructions and resources into the current conversation when the task at hand matches its description.\n\nThe skill ID must match an available skill or a skill explicitly referenced by the user.";
pub const ID_DESCRIPTION: &str = "The ID of an available skill or a skill explicitly referenced by the user";

/// What the system prompt says about skills; None when the model is told of none.
pub fn guidance<'a>(skills: impl Iterator<Item = &'a Skill>) -> Option<String> {
    let mut skills: Vec<_> = skills.filter(|s| s.offered()).collect();
    skills.sort_by_key(|s| (s.id.to_lowercase(), &s.id));
    let entries: String = skills
        .iter()
        .map(|s| {
            format!(
                "  <skill>\n    <id>{}</id>\n    <name>{}</name>\n    <description>{}</description>\n  </skill>\n",
                s.id,
                s.name,
                s.description.as_deref().unwrap_or_default()
            )
        })
        .collect();
    (!entries.is_empty()).then(|| {
        format!("Skills provide specialized instructions and workflows for specific tasks.\nUse the skill tool to load a skill when a task matches its description.\nThe user may also invoke a skill directly. When that happens, its instructions appear in the conversation as a <skill_content> block, the same shape the skill tool returns. A skill that is already present this way does not need to be invoked again.\n<available_skills>\n{entries}</available_skills>")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(id: &str, description: Option<&str>) -> Skill {
        Skill {
            id: id.into(),
            name: id.to_uppercase(),
            description: description.map(Into::into),
            autoinvoke: None,
            path: format!("/s/{id}/SKILL.md").into(),
            content: "\n# Steps\n".into(),
        }
    }

    #[test]
    fn the_model_is_told_of_described_skills_in_order_and_not_of_the_users_own() {
        let mine = Skill { autoinvoke: Some(false), ..skill("mine", Some("Only by hand")) };
        let all = [skill("review", Some("Reviews")), mine, skill("bare", None), skill("Deploy", Some("Deploys"))];
        let text = guidance(all.iter()).unwrap();
        assert!(text.ends_with("<available_skills>\n  <skill>\n    <id>Deploy</id>\n    <name>DEPLOY</name>\n    <description>Deploys</description>\n  </skill>\n  <skill>\n    <id>review</id>\n    <name>REVIEW</name>\n    <description>Reviews</description>\n  </skill>\n</available_skills>"), "{text}");
        assert!(!text.contains("mine") && !text.contains("bare"));
        assert_eq!(guidance(all[1..3].iter()), None);
    }

    #[test]
    fn a_loaded_skill_names_its_folder_and_ten_of_its_files() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["SKILL.md", ".env", "a/SKILL.md", "a/one.md", "node_modules/x.js", "scripts/run.sh"] {
            let to = dir.path().join(f);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, "x").unwrap();
        }
        let s = Skill { path: dir.path().join("SKILL.md"), ..skill("deploy", None) };
        let at = dir.path().display();
        assert_eq!(s.text(), format!("<skill_content name=\"DEPLOY\">\n# Skill: DEPLOY\n\n# Steps\n\nBase directory for this skill: {at}\nRelative paths in this skill (e.g., scripts/, reference/) are relative to this base directory.\nNote: file list is sampled.\n\n<skill_files>\n<file>{at}/.env</file>\n<file>{at}/a/one.md</file>\n<file>{at}/scripts/run.sh</file>\n</skill_files>\n</skill_content>"));
        for i in 0..20 {
            std::fs::write(dir.path().join(format!("f{i}")), "").unwrap();
        }
        assert_eq!(s.text().matches("<file>").count(), 10);
        let flat = Skill { path: dir.path().join("deploy.md"), ..s };
        assert!(!flat.text().contains("<file>") && !flat.owns_folder());
    }
}
