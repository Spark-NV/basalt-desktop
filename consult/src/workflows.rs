//! What a consultation can be for. Each is data: what the local model looks for first, what the asked models get to do,
//! and what the local model does with their answers.
use serde::Serialize;

#[derive(Serialize, Debug)]
pub struct Workflow {
    pub id: &'static str,
    pub name: &'static str,
    /// What the popup says of it.
    pub about: &'static str,
    /// The roles handed out, in the order of the models.
    pub roles: &'static [&'static str],
    /// What the local model finds out before anyone is asked; empty when nobody has to look first.
    #[serde(skip)]
    pub look: &'static str,
    /// What the asked models are to do.
    #[serde(skip)]
    pub ask: &'static str,
    /// What the local model does with the answers.
    #[serde(skip)]
    pub then: &'static str,
    /// It ends in a plan the user approves, so the chat is in plan mode.
    pub plan: bool,
}

/// How a local model goes about answers from outside.
pub const CHECK: &str = "Work through the answers like this:\n\
    1. Put the points that mean the same together. Note which models raised each.\n\
    2. Look up every point in the project yourself, with your tools. Mark it confirmed, wrong or unsure, and say what \
    you saw, as file:line. That several models agree proves nothing.\n\
    3. Give the user one list, the most important first: the point, its mark, who raised it. Put the wrong ones last, \
    in one line each.";

const FIX: &str =
    "Then ask the user which of the confirmed points to work on. Do those, one after the other, with the \
    smallest change that solves each. Run the tests that fit. When the change is large or risky, consult the models \
    once more with the changed files and ask what was missed.";

pub static ALL: &[Workflow] = &[
    Workflow {
        id: "review",
        name: "Review code",
        about: "Find bugs and weak spots. Your model checks every point in the code.",
        roles: &["reviewer", "security", "performance", "skeptic"],
        look: "Find the code this review is about and read it. Note what it is for, how its parts work together and \
            where it looks fragile.",
        ask: "Review this code.",
        then: FIX,
        plan: false,
    },
    Workflow {
        id: "debug",
        name: "Fix a problem",
        about: "Find the cause of a bug, agree on a fix and make it.",
        roles: &["debugger", "debugger", "skeptic", "architect"],
        look: "Investigate this problem. Follow it through the code from the symptom to where it can start. Note the \
            evidence, what you ruled out, and your best theory with how sure you are.",
        ask: "Find the root cause of this problem and the best fix.",
        then: "Settle on the cause that the evidence supports. Prove it first where you can, with a test that fails. \
            Tell the user the cause and the fix, then make it, and show that the problem is gone and the tests pass.",
        plan: false,
    },
    Workflow {
        id: "plan",
        name: "Plan something big",
        about: "Several expert plans, merged into one that you approve and your model builds.",
        roles: &["architect", "architect", "skeptic", "tester"],
        look: "Find the parts of the project this touches and read them. Note how they work today, which patterns to \
            follow, what is in the way, and an outline of how you would do it.",
        ask: "Say how this should be built.",
        then: "Compare the plans. Take the best of each, settle where they disagree and say why. Answer the skeptic's \
            points. Then reply with the one plan, in steps that can each be built and tested alone. Its first step is \
            to write the plan to ROADMAP.md, with a box to tick for each step. Tick each when it is done and checked.",
        plan: true,
    },
    Workflow {
        id: "ideas",
        name: "Feature ideas",
        about: "Suggestions for your project, sorted by what they are worth.",
        roles: &["designer", "architect", "designer", "skeptic"],
        look:
            "Find out what this project does, for whom, what it has already and how it is built. Read its README and \
            the main files.",
        ask: "Suggest what to add or improve.",
        then: "Leave out what the project has already. Group the rest and sort it by value for the work. Then ask the \
            user which to go on with, and write a plan for that.",
        plan: false,
    },
    Workflow {
        id: "consensus",
        name: "Get a verdict",
        about: "Models argue for and against an idea, and you see where they agree.",
        roles: &["supporter", "skeptic", "advisor", "advisor"],
        look: "Find what in the project bears on this question and read it. Note the facts, not an opinion.",
        ask: "Judge this proposal.",
        then: "Then give the verdict: where they agree, where they differ and why, which arguments hold for this \
            project, and what you recommend.",
        plan: false,
    },
    Workflow {
        id: "security",
        name: "Security check",
        about: "Look for holes an attacker could use.",
        roles: &["security", "security", "skeptic", "reviewer"],
        look:
            "Map what is exposed: where input comes in, how access is checked, where secrets, files and commands are \
            handled. Read that code.",
        ask: "Audit this code for security.",
        then: FIX,
        plan: false,
    },
    Workflow {
        id: "refactor",
        name: "Clean up code",
        about: "Make code easier to work with, without changing what it does.",
        roles: &["refactorer", "reviewer", "skeptic", "tester"],
        look: "Read the code this is about and what uses it. Note what makes it hard to change and which tests hold \
        it.",
        ask: "Say how to improve the structure of this code.",
        then: FIX,
        plan: false,
    },
    Workflow {
        id: "tests",
        name: "Write tests",
        about: "Find the cases nobody tested, and test them.",
        roles: &["tester", "skeptic", "tester", "security"],
        look: "Read the code this is about and its tests. Note how tests are written and run here, and what is not \
        covered.",
        ask: "Name the tests that are missing.",
        then: "Leave out what is tested already. Write the tests that are worth it, in the style of those that exist, \
            and run them. A test that fails has found a bug or is wrong: find out which, and tell the user.",
        plan: false,
    },
    Workflow {
        id: "precommit",
        name: "Check before commit",
        about: "A last look at your changes before you commit them.",
        roles: &["reviewer", "skeptic", "tester", "security"],
        look:
            "Look at the changes that are not committed (git status, git diff) and read the changed files. Note what \
            the changes are for and what depends on them. Put the diff in your report.",
        ask: "Look for what these changes break or forget. Answer with go or no-go first.",
        then: "Run the tests. Then say whether to commit: go or no-go, and what has to be fixed first. Do not commit.",
        plan: false,
    },
    Workflow {
        id: "ask",
        name: "Just ask",
        about: "Any question, answered by several models.",
        roles: &["advisor", "advisor", "skeptic", "advisor"],
        look: "",
        ask: "Answer this question.",
        then: "Then answer the question yourself, with the best of what they said. Say where they disagree.",
        plan: false,
    },
];

pub fn of(id: &str) -> Option<&'static Workflow> {
    ALL.iter().find(|w| w.id == id)
}

/// The end of what a subagent is told that looks first.
pub const REPORT: &str = "Change nothing. End with your report: what you found, with file:line, and then a last block \
    that lists the files another expert needs to judge this, the most important first, at most 25:\n\
    ```files\npath/of/one.rs\npath/of/another.rs\n```";

/// The report, and the files it lists.
pub fn report(said: &str) -> (String, Vec<String>) {
    let Some(start) = said.rfind("```files") else { return (said.trim().into(), vec![]) };
    let block = &said[start + "```files".len()..];
    let (block, after) = block.split_once("```").unwrap_or((block, ""));
    let line = |l: &str| l.trim().trim_start_matches(['-', '*']).trim().trim_matches('`').to_owned();
    let files = block.lines().map(line).filter(|l| !l.is_empty()).collect();
    (format!("{}\n{}", said[..start].trim(), after.trim()).trim().into(), files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_workflow_names_roles_that_exist() {
        let roles = crate::roles::built_in();
        for w in ALL {
            assert_eq!(w.roles.len(), 4, "{}", w.id);
            assert!(w.roles.iter().all(|r| roles.iter().any(|x| x.id == *r)), "{}", w.id);
            assert!(std::ptr::eq(of(w.id).unwrap(), w));
        }
    }

    #[test]
    fn a_report_gives_its_files() {
        let (said, files) = report("Found it in a.rs:3.\n\n```files\nsrc/a.rs\n- `b.md`\n\n```\nBye");
        assert_eq!((said.as_str(), files), ("Found it in a.rs:3.\nBye", vec!["src/a.rs".to_owned(), "b.md".into()]));
        assert_eq!(report("Nothing."), ("Nothing.".into(), vec![]));
        assert_eq!(report("x\n```files\na").1, ["a"]);
    }
}
