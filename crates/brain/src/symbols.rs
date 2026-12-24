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
        pattern: r#"^\s*(?:#\[.*?\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:(?:unsafe|safe)\s+)?(?:extern\s+(?:"[^"]*"\s+)?)?(?:fn|struct|enum|trait|type|mod|union|macro_rules!|const|static)\s+(?:(?:mut|ref)\s+)?(?:r#)?([A-Za-z_]\w*)"#,
    },
    Rules {
        name: "Python",
        extensions: &["py", "pyi"],
        pattern: r"^\s*(?:async\s+)?(?:def|class)\s+([A-Za-z_]\w*)\s*[(:\[]|^([A-Z][A-Z0-9_]{2,})\s*(?::[^=]+)?=",
    },
    Rules {
        name: "JavaScript/TypeScript",
        extensions: &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "vue", "svelte"],
        pattern: r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?(?:async\s+)?(?:function\*?|class|interface|type|(?:const\s+)?enum|namespace)\s+([A-Za-z_$][\w$]*)|^(?:export\s+)?(?:declare\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)|^(?:module\.)?exports\.([A-Za-z_$][\w$]*)\s*=(?:[^=]|$)|^[A-Za-z_$][\w$.]*\.prototype\.([A-Za-z_$][\w$]*)\s*=(?:[^=]|$)",
    },
    Rules {
        name: "Go",
        extensions: &["go"],
        pattern: r"^(?:func\s+(?:\([^)]*\)\s*)?|type\s+|var\s+|const\s+)([A-Za-z_]\w*(?:\s*,\s*[A-Za-z_]\w*)*)",
    },
    Rules {
        name: "Java/Kotlin/C#",
        extensions: &["java", "kt", "kts", "cs", "scala"],
        pattern: r"^\s*(?:[a-z-]+\s+)*(?:class|@?interface|enum|record|trait|struct|def)\s+([A-Za-z_]\w*)|^\s*(?:[a-z]+\s+)*object\s+([A-Za-z_]\w*)\s*(?:[{:(]|extends\b|with\b|$)|^\s*(?:[a-z]+\s+)*const\s+val\s+([A-Za-z_]\w*)|^(?:[a-z]+\s+)*va[lr]\s+([A-Za-z_]\w*)|^\s+(?:(?:public|private|protected)\s+)?(?:static\s+final|final\s+static)\s+[\w<>\[\],.? ]+\s+([A-Za-z_]\w*)\s*=|^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:[a-z]+\s+)*fun\s+(?:<.*?>\s+)?(?:[\w<>?, *.:]*\.)?([A-Za-z_]\w*)\s*\(|^\s+(?:(?:public|private|protected|internal|static|final|override|async|virtual|abstract|synchronized)\s+)+[\w<>\[\],.? ]+\s+([A-Za-z_]\w*)\s*\(",
    },
    Rules {
        name: "C/C++",
        extensions: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm"],
        pattern: r"^\s*(?:typedef\s+)?(?:struct|class|enum|union|namespace)\s+([A-Za-z_]\w*)\s*[:{]|^#define\s+([A-Za-z_]\w*)|^[A-Za-z_][\w\s*&:<>,]*?[\s*&]([A-Za-z_][\w:~]*)\s*\([^;]*(?:\{.*)?$|^([A-Za-z_]\w*(?:::~?\w+)+)\s*\([^;]*(?:\{.*)?$",
    },
    Rules {
        name: "Swift",
        extensions: &["swift"],
        pattern: r"^\s*(?:@\w+\s+)*(?:[a-z]+\s+)*(?:func|class|struct|enum|protocol|actor|extension|typealias)\s+([A-Za-z_]\w*)",
    },
    Rules {
        name: "Ruby",
        extensions: &["rb", "rake"],
        pattern: r"^\s*(?:def\s+(?:self\.)?|class\s+|module\s+)([A-Za-z_]\w*(?:::\w+)*[?!]?)",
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
    Rules {
        name: "Lua",
        extensions: &["lua"],
        pattern: r"^\s*(?:local\s+)?function\s+([A-Za-z_][\w.:]*)|^\s*(?:local\s+)?([A-Za-z_][\w.:]*)\s*=\s*function\b",
    },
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
    Rules {
        name: "CSS",
        extensions: &["css", "scss", "less"],
        pattern: r"^\s*([.#][A-Za-z_][\w-]*)(?:[^;]*\{|[^;{]*,\s*$)",
    },
    Rules { name: "Markdown", extensions: &["md", "mdx"], pattern: r"^#{1,2}\s+(.{2,50})" },
];

/// Methods without a keyword look like calls. Only what follows the closing bracket, perhaps lines
/// later, tells them apart: (language, pattern up to the opening bracket, what must follow).
const METHODS: &[(&str, &str, &str)] = &[
    (
        "JavaScript/TypeScript",
        r"^\s+(?:(?:public|private|protected|static|async|get|set|override)\s+)*\*?(#?[A-Za-z_$][\w$]*)\s*(?:<[^(]*>)?\(",
        r"^\s*(?::[^=;]*)?\{",
    ),
    (
        "Java/Kotlin/C#",
        r"^\s+(?:@\w+(?:\([^)]*\))?\s+)*(?:[a-z]+\s+)*(?:<[^(]*>\s+)?[A-Za-z_][\w.]*(?:<[^()=]*>)?(?:\[[\],]*\])*\??\s+([A-Za-z_]\w*)\s*(?:<[^()]*>)?\(",
        r"^\s*(?:(?:throws|where|default)\s[^;{]*)?(?:\{|;|=>|//|$)",
    ),
];

/// Names that count only directly inside a certain block: (language, first line of the block, pattern).
const MEMBERS: &[(&str, &str, &str)] = &[
    (
        "JavaScript/TypeScript",
        r"^[^/*]*\bclass\b",
        r"^\s+(?:(?:public|private|protected|static|override|readonly)\s+)*(#?[A-Za-z_$][\w$]*)[?!]?\s*(?::.*?)?=\s*(?:async\b\s*)?(?:<[^(]*>\s*)?(?:\(|[\w$]+\s*=>|function\b)",
    ),
    (
        "Go",
        r"^(?:const|var|type)\s*\(\s*(?://.*)?$",
        r"^\s+([A-Za-z_]\w*(?:\s*,\s*[A-Za-z_]\w*)*)(?:[\s\[=]|$)",
    ),
];

const NOT_NAMES: &[&str] =
    &["if", "for", "while", "switch", "catch", "return", "function", "else", "constructor", "_"];

/// Before a name and a bracket, these mean a call and not a type: `return foo(`, `else if (`.
const NOT_TYPES: &[&str] = &[
    "return", "else", "new", "throw", "await", "yield", "case", "assert", "do", "in", "is", "as", "not",
    "and", "or", "goto", "select", "where", "on", "by", "equals",
];

/// The last part of a name: `bar` for `Foo::bar`, `M.bar`, `.bar`, `#bar` and `bar()`.
pub(crate) fn short(name: &str) -> &str {
    let name = name.trim().trim_end_matches("()");
    name.rsplit(['.', ':', '#', '\\']).find(|s| !s.is_empty()).unwrap_or(name)
}

fn rule_for(path: &Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    RULES.iter().position(|r| r.extensions.contains(&ext.as_str()))
}

pub fn language(path: &Path) -> Option<&'static str> {
    rule_for(path).map(|i| RULES[i].name)
}

/// Full Unicode classes make each pattern take megabytes, so these ranges stand in for all letters
/// beyond ASCII.
fn compile(pattern: &str) -> Regex {
    const MORE: &str = r"\x{C0}-\x{1FFF}\x{2C00}-\x{2DFF}\x{3040}-\x{D7FF}";
    let small = pattern
        .replace(r"\w", &format!("[0-9A-Za-z_{MORE}]"))
        .replace("[A-Za-z_", &format!("[A-Za-z_{MORE}"))
        .replace(r"\s", r"[ \t]");
    Regex::new(&small).expect("built-in pattern")
}

struct Compiled {
    line: Regex,
    method: Option<(Regex, Regex)>,
    member: Option<(Regex, Regex)>,
}

fn compiled(i: usize) -> &'static Compiled {
    static ALL: [OnceLock<Compiled>; RULES.len()] = [const { OnceLock::new() }; RULES.len()];
    let pair = |list: &[(&str, &str, &str)]| {
        list.iter().find(|x| x.0 == RULES[i].name).map(|x| (compile(x.1), compile(x.2)))
    };
    ALL[i].get_or_init(|| Compiled {
        line: compile(RULES[i].pattern),
        method: pair(METHODS),
        member: pair(MEMBERS),
    })
}

fn name_in<'a>(re: &Regex, line: &'a str) -> Option<&'a str> {
    re.captures(line)?.iter().skip(1).flatten().next().map(|m| m.as_str().trim())
}

/// What follows the bracket that closes the one opened just before `from` in the first line.
fn after_bracket<'a>(lines: &[&'a str], from: usize) -> Option<&'a str> {
    let mut depth = 1;
    let mut from = from;
    for line in lines.iter().take(60) {
        let bytes = line.as_bytes();
        let mut i = from;
        from = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'/' if bytes.get(i + 1) == Some(&b'/') => break,
                // A bracket inside a text does not count.
                q @ (b'"' | b'\'' | b'`') => {
                    i += bytes[i + 1..].iter().position(|b| *b == q).map_or(0, |n| n + 1);
                }
                _ => {}
            }
            i += 1;
            if depth == 0 {
                return Some(&line[i..]);
            }
        }
    }
    None
}

fn method<'a>((start, end): &(Regex, Regex), lines: &[&'a str]) -> Option<&'a str> {
    let c = start.captures(lines[0])?;
    let name = c.get(1)?;
    let before = &lines[0][..name.start()];
    if NOT_NAMES.contains(&name.as_str()) || before.split_whitespace().any(|w| NOT_TYPES.contains(&w)) {
        return None;
    }
    end.is_match(after_bracket(lines, c.get(0)?.end())?).then_some(name.as_str())
}

pub(crate) fn definitions(path: &Path, text: &str) -> Vec<Definition> {
    let Some(i) = rule_for(path) else { return vec![] };
    let rules = compiled(i);
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Definition> = vec![];
    // The lines around the current one, going by indentation, and whether each opens a block of members.
    let mut around: Vec<(usize, bool)> = vec![];
    for (n, line) in lines.iter().enumerate() {
        if line.len() > 400 || line.trim().is_empty() {
            continue;
        }
        let mut found = name_in(&rules.line, line);
        if let Some((block, member)) = &rules.member {
            let indent = line.len() - line.trim_start().len();
            while around.last().is_some_and(|a| a.0 >= indent) {
                around.pop();
            }
            if found.is_none() && around.last().is_some_and(|a| a.1) {
                found = name_in(member, line);
            }
            around.push((indent, block.is_match(line)));
        }
        let found = found.or_else(|| method(rules.method.as_ref()?, &lines[n..]));
        // Go can name several things in one line; a heading may simply contain a comma.
        let one = RULES[i].name == "Markdown";
        for name in found.into_iter().flat_map(|f| f.split(|c| c == ',' && !one)).map(str::trim) {
            if !NOT_NAMES.contains(&name) {
                out.push(Definition { name: name.to_string(), line: n as u32 + 1 });
            }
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
        for i in 0..RULES.len() {
            compiled(i);
        }
    }

    #[test]
    fn typescript_members() {
        let text = "\
export const enum Color { Red }
export class Panel extends Base<Props> {
  count = (1);
  private onClick = async (e: Event): Promise<void> => {
    total = (a + b);
    later = () => {};
  };
  static pick = <T,>(x: T) => x;
  handler: (e: Event) => void = e => {};
  async load(
    url: string,
    done: () => void = () => {},
  ): Promise<{ ok: boolean }> {
    call(
      url,
    );
    describe(\"a) {\", () => {
    });
    if (
      url
    ) {
    }
  }
  each(cb: (x: number) => void): void {
  }
  /**
   * example(a) { }
   */
  *each2() {
  }
  get size() { return this.#n; }
}
const x = 1;
";
        let want =
            ["Color", "Panel", "count", "onClick", "pick", "handler", "load", "each", "each2", "size", "x"];
        assert_eq!(names("a.ts", text), want);
    }

    #[test]
    fn java_kotlin_and_csharp_methods() {
        let text = "\
class A {
    @Override public String toString() {
    void plain(int a) {
    Map<String, List<X>> wide(
            int a,
            int b) throws IOException {
        return foo(a);
        throw new Foo(a);
        call(a);
        if (a) {
        } else if (b) {
        else if (b) {
        else foo(b);
        String s = foo(a);
        new Thread(a) {
    <T> T[] any(T a) {
    int size();
";
        assert_eq!(names("A.java", text), ["A", "toString", "plain", "wide", "any", "size"]);
        let text = "\
fun <T> pick(a: List<T>): T = a.first()
fun String.shout() = uppercase()
private inline fun <K, V : Any> Map<K, V>.second(f: (a.B) -> C): V? {
@Composable fun Screen(a: a.B) {
fun interface Go {
enum class Kind {
";
        assert_eq!(names("a.kt", text), ["pick", "shout", "second", "Screen", "Go", "Kind"]);
        let text = "class A\n{\n    Task<int> Run<T>(T a)\n    {\n        await Go(a);\n    int Two(int a) => a * 2;\n";
        assert_eq!(names("a.cs", text), ["A", "Run", "Two"]);
    }

    #[test]
    fn words_that_only_look_like_definitions() {
        let text = "\"\"\"The\n    class that holds it, or\n    def of the word\n\"\"\"\nclass A:\n    def größe(self):\n";
        assert_eq!(names("a.py", text), ["A", "größe"]);
        let text = "class A {\n    void Click(\n        object sender,\n        object e)\n    {\n    object field = 1;\n";
        assert_eq!(names("a.cs", text), ["A", "Click"]);
    }

    #[test]
    fn less_common_definitions() {
        let text = "#[derive(Debug)] pub struct A;\nfn r#type() {}\n#[test] fn b() {}";
        assert_eq!(names("a.rs", text), ["A", "type", "b"]);
        let text = "exports.one = 1;\nmodule.exports.two = function () {};\nFoo.prototype.three = f;\nif (x) {}\nexports.four == 4;";
        assert_eq!(names("a.js", text), ["one", "two", "three"]);
        let text = "public @interface Note {\npublic non-sealed class B {\n    private static final Map<String, X> TABLE = f();\n    static final int MAX = 3;";
        assert_eq!(names("A.java", text), ["Note", "B", "TABLE", "MAX"]);
        let text = "const val MAX = 3\nprivate val table = 1\ncompanion object {\n    const val INNER = 1\n    val local = 2\ndata object Empty\nobject Main : App() {";
        assert_eq!(names("a.kt", text), ["MAX", "table", "INNER", "Empty", "Main"]);
        assert_eq!(names("a.go", "var a, b int\nfunc F[T any, U any](x T) {"), ["a", "b", "F"]);
    }

    #[test]
    fn names_in_go_blocks() {
        let text = "\
const (
\tFirst = iota // one
\tSecond

\tA, B = 1, 2
)
var (
\ttable = map[string]int{
\t\t\"x\": 1,
\t}
\tplain int
)
type (
\tPair[T any] struct {
\t\tLeft T
\t}
\tID string
)
import (
\tf \"fmt\"
)
func main() {
\tx = 1
}
";
        let want = ["First", "Second", "A", "B", "table", "plain", "Pair", "ID", "main"];
        assert_eq!(names("a.go", text), want);
    }

    #[test]
    fn other_forms() {
        let text =
            "pub extern \"C\" fn a() {}\npub const unsafe extern fn b() {}\nextern \"C\" {\n    fn c();\n}";
        assert_eq!(names("a.rs", text), ["a", "b", "c"]);
        let text =
            "int Foo::bar(int a) {\nFoo::Foo(int a)\nFoo::~Foo() {\nint one() { return 1; }\nstd::sort(a);";
        assert_eq!(names("a.cpp", text), ["Foo::bar", "Foo::Foo", "Foo::~Foo", "one"]);
        let text = "function M.foo(a)\nfunction M:go()\nM.set = function(a)\nlocal x = 1";
        assert_eq!(names("a.lua", text), ["M.foo", "M:go", "M.set"]);
        assert_eq!(names("a.css", ".a,\n.b:hover {\n  margin: .5em;\n}\n#c { top: 0; }"), [".a", ".b", "#c"]);
        assert_eq!(names("a.rb", "class A::B < C\ndef self.ok?\ndef save!"), ["A::B", "ok?", "save!"]);
        let parts = ["M.foo", "Foo::foo", ".foo", "User#foo", "foo()", "foo"].map(short);
        assert_eq!(parts, ["foo"; 6]);
    }
}
