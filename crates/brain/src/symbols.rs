//! Finds definitions with one small pattern set per language.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "l")]
    pub line: u32,
}

struct Rules {
    name: &'static str,
    extensions: &'static [&'static str],
    pattern: &'static str,
}

const RULES: &[Rules] = &[
    Rules {
        name: "Rust",
        extensions: &["rs"],
        pattern: r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:fn|struct|enum|trait|type|mod|union|macro_rules!|const|static)\s+(?:mut\s+)?([A-Za-z_]\w*)",
    },
    Rules {
        name: "Python",
        extensions: &["py", "pyi"],
        pattern: r"^\s*(?:async\s+)?(?:def|class)\s+([A-Za-z_]\w*)|^([A-Z][A-Z0-9_]{2,})\s*(?::[^=]+)?=",
    },
    Rules {
        name: "JavaScript/TypeScript",
        extensions: &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "vue", "svelte"],
        pattern: r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?(?:async\s+)?(?:function\*?|class|interface|type|enum|namespace)\s+([A-Za-z_$][\w$]*)|^(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)|^\s+(?:public\s+|private\s+|protected\s+|static\s+|async\s+|get\s+|set\s+)*([A-Za-z_$][\w$]*)\s*\([^)]*\)\s*(?::\s*[^{=]+)?\{\s*$",
    },
    Rules {
        name: "Go",
        extensions: &["go"],
        pattern: r"^(?:func\s+(?:\([^)]*\)\s*)?|type\s+|var\s+|const\s+)([A-Za-z_]\w*)",
    },
    Rules {
        name: "Java/Kotlin/C#",
        extensions: &["java", "kt", "kts", "cs", "scala"],
        pattern: r"^\s*(?:[a-z]+\s+)*(?:class|interface|enum|record|object|trait|fun|struct)\s+([A-Za-z_]\w*)|^\s+(?:(?:public|private|protected|internal|static|final|override|async|virtual)\s+)+[\w<>\[\],.? ]+\s+([A-Za-z_]\w*)\s*\(",
    },
    Rules {
        name: "C/C++",
        extensions: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm"],
        pattern: r"^\s*(?:typedef\s+)?(?:struct|class|enum|union|namespace)\s+([A-Za-z_]\w*)\s*[:{]|^#define\s+([A-Za-z_]\w*)|^[A-Za-z_][\w\s*&:<>,]*?[\s*&]([A-Za-z_][\w:~]*)\s*\([^;]*$",
    },
    Rules {
        name: "Swift",
        extensions: &["swift"],
        pattern: r"^\s*(?:@\w+\s+)*(?:[a-z]+\s+)*(?:func|class|struct|enum|protocol|actor|extension|typealias)\s+([A-Za-z_]\w*)",
    },
    Rules {
        name: "Ruby",
        extensions: &["rb", "rake"],
        pattern: r"^\s*(?:def\s+(?:self\.)?|class\s+|module\s+)([A-Za-z_]\w*[?!]?)",
    },
    Rules {
        name: "PHP",
        extensions: &["php"],
        pattern: r"^\s*(?:[a-z]+\s+)*(?:function|class|interface|trait|enum)\s+&?([A-Za-z_]\w*)",
    },
    Rules {
        name: "Shell",
        extensions: &["sh", "bash", "zsh"],
        pattern: r"^\s*(?:function\s+)?([A-Za-z_][\w-]*)\s*\(\)",
    },
    Rules { name: "Lua", extensions: &["lua"], pattern: r"^\s*(?:local\s+)?function\s+([A-Za-z_][\w.:]*)" },
    Rules {
        name: "Elixir",
        extensions: &["ex", "exs"],
        pattern: r"^\s*(?:defp?|defmodule|defmacro)\s+([A-Za-z_][\w.?!]*)",
    },
    Rules { name: "Zig", extensions: &["zig"], pattern: r"^\s*(?:pub\s+)?(?:fn|const|var)\s+([A-Za-z_]\w*)" },
    Rules {
        name: "SQL",
        extensions: &["sql"],
        pattern: r#"(?i)^\s*create\s+(?:or\s+replace\s+)?(?:table|view|function|procedure|index|type)\s+(?:if\s+not\s+exists\s+)?["`]?([A-Za-z_][\w.]*)"#,
    },
    Rules { name: "HTML", extensions: &["html", "htm"], pattern: r#"\bid="([A-Za-z_][\w-]*)""# },
    Rules { name: "CSS", extensions: &["css", "scss", "less"], pattern: r"^\s*([.#][A-Za-z_][\w-]*)[^;]*\{" },
    Rules { name: "Markdown", extensions: &["md", "mdx"], pattern: r"^#{1,2}\s+(.{2,50})" },
];

const NOT_NAMES: &[&str] =
    &["if", "for", "while", "switch", "catch", "return", "function", "else", "constructor", "_"];

fn rule_for(path: &Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    RULES.iter().position(|r| r.extensions.contains(&ext.as_str()))
}

pub fn language(path: &Path) -> Option<&'static str> {
    rule_for(path).map(|i| RULES[i].name)
}

/// Full Unicode classes make each pattern take megabytes; code names rarely need them.
fn compile(pattern: &str) -> Regex {
    let small = pattern.replace(r"\w", "[0-9A-Za-z_]").replace(r"\s", r"[ \t]");
    Regex::new(&small).expect("built-in pattern")
}

pub(crate) fn definitions(path: &Path, text: &str) -> Vec<Definition> {
    static COMPILED: [OnceLock<Regex>; RULES.len()] = [const { OnceLock::new() }; RULES.len()];
    let Some(i) = rule_for(path) else { return vec![] };
    let re = COMPILED[i].get_or_init(|| compile(RULES[i].pattern));
    let mut out: Vec<Definition> = vec![];
    for (n, line) in text.lines().enumerate() {
        if line.len() > 400 {
            continue;
        }
        let Some(c) = re.captures(line) else { continue };
        let Some(name) = c.iter().skip(1).flatten().next().map(|m| m.as_str().trim()) else { continue };
        if !NOT_NAMES.contains(&name) && out.len() < 400 {
            out.push(Definition { name: name.to_string(), line: n as u32 + 1 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(file: &str, text: &str) -> Vec<String> {
        definitions(Path::new(file), text).into_iter().map(|d| d.name).collect()
    }

    #[test]
    fn common_languages() {
        assert_eq!(names("a.rs", "pub(crate) async fn go() {}\nstruct A;\nlet x = 1;"), ["go", "A"]);
        assert_eq!(
            names("a.py", "class A:\n    def b(self): pass\nMAX_AGE = 3\nx = 1"),
            ["A", "b", "MAX_AGE"]
        );
        assert_eq!(
            names(
                "a.ts",
                "export default class A {\n  async run(x: number): void {\n    if (x) {\n  }\nexport const b = 1;"
            ),
            ["A", "run", "b"]
        );
        assert_eq!(names("a.go", "func (s *S) Run() {}\ntype T struct {"), ["Run", "T"]);
        assert_eq!(names("a.c", "static int add(int a, int b)\n{\n  call(a);\n"), ["add"]);
        assert_eq!(names("A.java", "public class A {\n  public static int go(int a) {"), ["A", "go"]);
        for r in RULES {
            compile(r.pattern);
        }
    }
}
