//! What each language of [`super`]'s lexer looks like: its names, comments, strings and words.

use super::TokenKind::{Str, Text};
use super::{After, Block, Esc, Form, KeyRule, Lang, Raw, Shape, Span};

const fn form(open: &'static str, close: &'static str, esc: Esc, span: Span) -> Form {
    Form {
        open,
        close,
        esc,
        span,
        kind: Str,
    }
}

const BACKSLASH: Esc = Esc::By('\\');
const DOUBLE: Form = form("\"", "\"", BACKSLASH, Span::Line);
const SINGLE: Form = form("'", "'", BACKSLASH, Span::Line);
const DOUBLE_LINES: Form = form("\"", "\"", BACKSLASH, Span::IfClosed);
const TRIPLE: Form = form("\"\"\"", "\"\"\"", BACKSLASH, Span::Always);
const TRIPLE_PLAIN: Form = form("\"\"\"", "\"\"\"", Esc::None, Span::Always);
/// A name in backticks (Kotlin, Swift, MySQL).
const NAME: Form = Form {
    kind: Text,
    ..form("`", "`", Esc::None, Span::Line)
};

const NULL_WORDS: &[&str] = &["false", "null", "true"];
const NIL_WORDS: &[&str] = &["false", "nil", "true"];

const C_BLOCK: Block = Block {
    open: "/*",
    close: "*/",
    nested: false,
    whole_lines: false,
};
const NESTED: Block = Block {
    nested: true,
    ..C_BLOCK
};

/// The at-rules of the CSS specifications and Sass, and the flags of a declaration.
#[rustfmt::skip]
const AT_RULES: &[&str] = &[
    "!default", "!global", "!important", "!optional", "@at-root", "@charset", "@container", "@content",
    "@counter-style", "@debug", "@each", "@else", "@error", "@extend", "@font-face", "@font-feature-values", "@for",
    "@forward", "@function", "@if", "@import", "@include", "@keyframes", "@layer", "@media", "@mixin", "@namespace",
    "@page", "@property", "@return", "@scope", "@starting-style", "@supports", "@use", "@view-transition", "@warn",
    "@while",
];

/// The pseudo-classes of Selectors Level 4 and HTML, the pseudo-elements that may have one colon, and the browsers' own in
/// daily use: `a:hover,` is a selector, `font-family:Arial,` a declaration. A browser's own is listed whole, since a value
/// can start like one (`display:-webkit-box,`).
#[rustfmt::skip]
pub(super) const PSEUDO_CLASSES: &[&str] = &[
    "-moz-focusring", "-webkit-any-link", "-webkit-autofill", "-webkit-full-screen", "active", "after", "any-link",
    "autofill", "before", "checked", "default", "defined", "dir", "disabled", "empty", "enabled", "first-child",
    "first-letter", "first-line", "first-of-type", "focus", "focus-visible", "focus-within", "fullscreen", "has",
    "hover", "in-range", "indeterminate", "invalid", "is", "lang", "last-child", "last-of-type", "link", "local-link",
    "modal", "not", "nth-child", "nth-last-child", "nth-last-of-type", "nth-of-type", "only-child", "only-of-type",
    "open", "optional", "out-of-range", "placeholder-shown", "popover-open", "read-only", "read-write", "required",
    "root", "scope", "target", "user-invalid", "user-valid", "valid", "visited", "where",
];

/// The Rust Reference, "Keywords": the strict ones.
#[rustfmt::skip]
const RUST: &[&str] = &[
    "Self", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
    "static", "struct", "super", "trait", "type", "unsafe", "use", "where", "while",
];

/// The Go Programming Language Specification, "Keywords".
#[rustfmt::skip]
const GO: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for", "func", "go",
    "goto", "if", "import", "interface", "map", "package", "range", "return", "select", "struct", "switch", "type",
    "var",
];

/// The Python Language Reference, "Keywords" (the soft ones, `match` and `type`, are names as often).
#[rustfmt::skip]
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
    "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass",
    "raise", "return", "try", "while", "with", "yield",
];

/// C23, 6.4.1 "Keywords", with the older spellings.
#[rustfmt::skip]
const C: &[&str] = &[
    "_Alignas", "_Alignof", "_Atomic", "_BitInt", "_Bool", "_Complex", "_Decimal128", "_Decimal32", "_Decimal64",
    "_Generic", "_Imaginary", "_Noreturn", "_Static_assert", "_Thread_local", "alignas", "alignof", "auto", "bool",
    "break", "case", "char", "const", "constexpr", "continue", "default", "do", "double", "else", "enum", "extern",
    "float", "for", "goto", "if", "inline", "int", "long", "register", "restrict", "return", "short", "signed",
    "sizeof", "static", "static_assert", "struct", "switch", "thread_local", "typedef", "typeof", "typeof_unqual",
    "union", "unsigned", "void", "volatile", "while",
];

/// C++23, [lex.key], with `final` and `override`.
#[rustfmt::skip]
const CPP: &[&str] = &[
    "alignas", "alignof", "and", "and_eq", "asm", "auto", "bitand", "bitor", "bool", "break", "case", "catch",
    "char", "char16_t", "char32_t", "char8_t", "class", "co_await", "co_return", "co_yield", "compl", "concept",
    "const", "const_cast", "consteval", "constexpr", "constinit", "continue", "decltype", "default", "delete", "do",
    "double", "dynamic_cast", "else", "enum", "explicit", "export", "extern", "final", "float", "for", "friend",
    "goto", "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept", "not", "not_eq", "operator",
    "or", "or_eq", "override", "private", "protected", "public", "register", "reinterpret_cast", "requires",
    "return", "short", "signed", "sizeof", "static", "static_assert", "static_cast", "struct", "switch", "template",
    "this", "thread_local", "throw", "try", "typedef", "typeid", "typename", "union", "unsigned", "using",
    "virtual", "void", "volatile", "wchar_t", "while", "xor", "xor_eq",
];

/// The Java Language Specification, 3.9 "Keywords", with the contextual ones that are seldom names.
#[rustfmt::skip]
const JAVA: &[&str] = &[
    "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const", "continue",
    "default", "do", "double", "else", "enum", "extends", "final", "finally", "float", "for", "goto", "if",
    "implements", "import", "instanceof", "int", "interface", "long", "native", "new", "package", "permits",
    "private", "protected", "public", "return", "sealed", "short", "static", "strictfp", "super", "switch",
    "synchronized", "this", "throw", "throws", "transient", "try", "var", "void", "volatile", "while",
];

/// The Kotlin documentation, "Keywords and operators": the hard ones, and the soft ones and modifiers that are
/// seldom names.
#[rustfmt::skip]
const KOTLIN: &[&str] = &[
    "abstract", "actual", "annotation", "as", "break", "by", "catch", "class", "companion", "const", "constructor",
    "continue", "crossinline", "do", "else", "enum", "expect", "external", "final", "finally", "for", "fun", "if",
    "import", "in", "infix", "init", "inline", "interface", "internal", "is", "lateinit", "noinline", "object",
    "open", "operator", "out", "override", "package", "private", "protected", "public", "reified", "return",
    "sealed", "super", "suspend", "tailrec", "this", "throw", "try", "typealias", "typeof", "val", "var", "vararg",
    "when", "where", "while",
];

/// The C# reference, "C# Keywords", with the contextual ones that are seldom names.
#[rustfmt::skip]
const CSHARP: &[&str] = &[
    "abstract", "as", "async", "await", "base", "bool", "break", "byte", "case", "catch", "char", "checked",
    "class", "const", "continue", "decimal", "default", "delegate", "do", "double", "else", "enum", "event",
    "explicit", "extern", "finally", "fixed", "float", "for", "foreach", "get", "goto", "if", "implicit", "in",
    "init", "int", "interface", "internal", "is", "lock", "long", "namespace", "new", "object", "operator", "out",
    "override", "params", "partial", "private", "protected", "public", "readonly", "record", "ref", "required",
    "return", "sbyte", "sealed", "set", "short", "sizeof", "stackalloc", "static", "string", "struct", "switch",
    "this", "throw", "try", "typeof", "uint", "ulong", "unchecked", "unsafe", "ushort", "using", "var", "virtual",
    "void", "volatile", "when", "where", "while", "with", "yield",
];

/// The Swift Programming Language, "Lexical Structure": the reserved ones, and the contextual ones that are seldom
/// names.
#[rustfmt::skip]
const SWIFT: &[&str] = &[
    "Any", "Self", "actor", "as", "associatedtype", "async", "await", "borrowing", "break", "case", "catch",
    "class", "consuming", "continue", "convenience", "default", "defer", "deinit", "didSet", "do", "dynamic",
    "else", "enum", "extension", "fallthrough", "fileprivate", "final", "for", "func", "get", "guard", "if",
    "import", "in", "indirect", "infix", "init", "inout", "internal", "is", "lazy", "let", "mutating",
    "nonisolated", "nonmutating", "open", "operator", "override", "postfix", "precedencegroup", "prefix", "private",
    "protocol", "public", "repeat", "required", "rethrows", "return", "self", "set", "some", "static", "struct",
    "subscript", "super", "switch", "throw", "throws", "try", "typealias", "unowned", "var", "weak", "where",
    "while", "willSet",
];

/// The Ruby documentation, "Keywords".
#[rustfmt::skip]
const RUBY: &[&str] = &[
    "BEGIN", "END", "__ENCODING__", "__FILE__", "__LINE__", "alias", "and", "begin", "break", "case", "class",
    "def", "defined?", "do", "else", "elsif", "end", "ensure", "for", "if", "in", "module", "next", "not", "or",
    "redo", "rescue", "retry", "return", "self", "super", "then", "undef", "unless", "until", "when", "while",
    "yield",
];

/// The PHP manual, "List of Keywords".
#[rustfmt::skip]
const PHP: &[&str] = &[
    "__halt_compiler", "abstract", "and", "array", "as", "break", "callable", "case", "catch", "class", "clone",
    "const", "continue", "declare", "default", "die", "do", "echo", "else", "elseif", "empty", "enddeclare",
    "endfor", "endforeach", "endif", "endswitch", "endwhile", "enum", "eval", "exit", "extends", "final", "finally",
    "fn", "for", "foreach", "function", "global", "goto", "if", "implements", "include", "include_once",
    "instanceof", "insteadof", "interface", "isset", "list", "match", "namespace", "new", "or", "print", "private",
    "protected", "public", "readonly", "require", "require_once", "return", "static", "switch", "throw", "trait",
    "try", "unset", "use", "var", "while", "xor", "yield",
];

/// The Lua 5.4 Reference Manual, 3.1.
#[rustfmt::skip]
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or",
    "repeat", "return", "then", "until", "while",
];

/// PostgreSQL's appendix "SQL Key Words", SQLite's "SQLite Keywords" and MySQL's "Keywords and Reserved Words": the
/// ones statements are made of, without the types.
#[rustfmt::skip]
const SQL_WORDS: &[&str] = &[
    "add", "all", "alter", "analyze", "and", "any", "array", "as", "asc", "begin", "between", "by", "cascade",
    "case", "cast", "check", "collate", "column", "commit", "conflict", "constraint", "create", "cross",
    "current_date", "current_time", "current_timestamp", "database", "default", "deferrable", "delete", "desc",
    "distinct", "do", "drop", "else", "end", "except", "exists", "explain", "fetch", "filter", "for", "foreign",
    "from", "full", "function", "grant", "group", "having", "if", "ilike", "in", "index", "inner", "insert",
    "instead", "intersect", "into", "is", "isnull", "join", "key", "lateral", "left", "like", "limit",
    "materialized", "natural", "not", "nothing", "notnull", "nulls", "offset", "on", "only", "or", "order", "outer",
    "over", "partition", "pragma", "primary", "procedure", "recursive", "references", "rename", "replace",
    "restrict", "returning", "returns", "revoke", "right", "rollback", "row", "rows", "savepoint", "schema",
    "select", "set", "similar", "some", "table", "temp", "temporary", "then", "to", "transaction", "trigger",
    "truncate", "union", "unique", "update", "user", "using", "vacuum", "values", "view", "when", "where", "window",
    "with", "without",
];

/// The Dockerfile reference.
#[rustfmt::skip]
const INSTRUCTIONS: &[&str] = &[
    "add", "arg", "cmd", "copy", "entrypoint", "env", "expose", "from", "healthcheck", "label", "maintainer",
    "onbuild", "run", "shell", "stopsignal", "user", "volume", "workdir",
];

/// The PowerShell documentation, "about_Reserved_Words".
#[rustfmt::skip]
const POWERSHELL: &[&str] = &[
    "begin", "break", "catch", "class", "clean", "continue", "data", "define", "do", "dynamicparam", "else",
    "elseif", "end", "enum", "exit", "filter", "finally", "for", "foreach", "from", "function", "hidden", "if",
    "in", "param", "process", "return", "static", "switch", "throw", "trap", "try", "until", "using", "var",
    "while",
];

/// A language with C's comments and strings; every other one is told by what differs.
const BASE: Lang = Lang {
    names: &[],
    shape: Shape::Code,
    line_comments: &["//"],
    comment_after: After::Anything,
    no_comment: None,
    block: Some(C_BLOCK),
    strings: &[DOUBLE, SINGLE],
    raw: Raw::None,
    prefixes: &[],
    keywords: &[],
    literals: &[],
    any_case: false,
    member: &[],
    labels: false,
    key: KeyRule::None,
    word_start: "",
    word_rest: "",
    word_tail: "",
    digit_quotes: false,
    dates: false,
};

/// What C and C++ share.
const C_FAMILY: Lang = Lang {
    digit_quotes: true,
    prefixes: &["l", "u", "u8"],
    literals: &["NULL", "false", "nullptr", "true"],
    ..BASE
};

const CSS: Lang = Lang {
    names: &["css"],
    line_comments: &[],
    keywords: AT_RULES,
    any_case: true,
    key: KeyRule::Css,
    word_start: "@!",
    word_rest: "-",
    ..BASE
};

const SQL: Lang = Lang {
    names: &["sql", "postgres", "postgresql", "sqlite"],
    line_comments: &["--"],
    strings: &[
        form("'", "'", Esc::Doubled, Span::IfClosed),
        // A quoted name.
        Form {
            kind: Text,
            ..form("\"", "\"", Esc::Doubled, Span::Line)
        },
        NAME,
    ],
    prefixes: &["b", "e", "n", "x"],
    keywords: SQL_WORDS,
    literals: NULL_WORDS,
    any_case: true,
    member: &["."],
    ..BASE
};

pub(super) static LANGS: &[Lang] = &[
    Lang {
        names: &["rust", "rs"],
        block: Some(NESTED),
        strings: &[DOUBLE_LINES],
        raw: Raw::Rust,
        prefixes: &["b", "c"],
        keywords: RUST,
        literals: &["false", "true"],
        ..BASE
    },
    Lang {
        names: &["go", "golang"],
        strings: &[DOUBLE, SINGLE, form("`", "`", Esc::None, Span::IfClosed)],
        keywords: GO,
        literals: NIL_WORDS,
        ..BASE
    },
    Lang {
        names: &["python", "py"],
        line_comments: &["#"],
        block: None,
        strings: &[
            TRIPLE,
            form("'''", "'''", BACKSLASH, Span::Always),
            DOUBLE,
            SINGLE,
        ],
        prefixes: &["b", "br", "f", "fr", "r", "rb", "rf", "rt", "t", "tr", "u"],
        keywords: PYTHON,
        literals: &["False", "None", "True"],
        ..BASE
    },
    Lang {
        names: &["c", "h"],
        keywords: C,
        ..C_FAMILY
    },
    Lang {
        names: &["cpp", "c++", "cc", "cxx", "hpp"],
        raw: Raw::Cpp,
        keywords: CPP,
        ..C_FAMILY
    },
    Lang {
        names: &["java"],
        strings: &[TRIPLE, DOUBLE, SINGLE],
        keywords: JAVA,
        literals: NULL_WORDS,
        ..BASE
    },
    Lang {
        names: &["kotlin", "kt"],
        block: Some(NESTED),
        strings: &[TRIPLE_PLAIN, DOUBLE, SINGLE, NAME],
        keywords: KOTLIN,
        literals: NULL_WORDS,
        member: &["."],
        ..BASE
    },
    Lang {
        names: &["csharp", "cs", "c#"],
        strings: &[
            form("$@\"", "\"", Esc::Doubled, Span::Always),
            form("@$\"", "\"", Esc::Doubled, Span::Always),
            form("@\"", "\"", Esc::Doubled, Span::Always),
            form("$\"", "\"", BACKSLASH, Span::Line),
            DOUBLE,
            SINGLE,
        ],
        raw: Raw::CSharp,
        keywords: CSHARP,
        literals: NULL_WORDS,
        ..BASE
    },
    Lang {
        names: &["swift"],
        block: Some(NESTED),
        strings: &[TRIPLE, DOUBLE, NAME],
        raw: Raw::Swift,
        keywords: SWIFT,
        literals: NIL_WORDS,
        member: &["."],
        labels: true,
        ..BASE
    },
    Lang {
        names: &["ruby", "rb"],
        line_comments: &["#"],
        block: Some(Block {
            open: "=begin",
            close: "=end",
            nested: false,
            whole_lines: true,
        }),
        keywords: RUBY,
        literals: NIL_WORDS,
        member: &["."],
        labels: true,
        word_tail: "?!",
        ..BASE
    },
    Lang {
        names: &["php"],
        line_comments: &["//", "#"],
        no_comment: Some("#["),
        keywords: PHP,
        literals: NULL_WORDS,
        any_case: true,
        member: &["->"],
        key: KeyRule::Variable { scoped: false },
        ..BASE
    },
    Lang {
        names: &["lua"],
        line_comments: &["--"],
        block: None,
        raw: Raw::Lua,
        keywords: LUA,
        literals: NIL_WORDS,
        ..BASE
    },
    SQL,
    Lang {
        names: &["mysql"],
        line_comments: &["--", "#"],
        strings: &[form("'", "'", BACKSLASH, Span::IfClosed), DOUBLE, NAME],
        ..SQL
    },
    Lang {
        names: &["toml"],
        line_comments: &["#"],
        block: None,
        strings: &[
            TRIPLE,
            form("'''", "'''", Esc::None, Span::Always),
            DOUBLE,
            form("'", "'", Esc::None, Span::Line),
        ],
        literals: &["false", "true"],
        key: KeyRule::Toml,
        dates: true,
        ..BASE
    },
    Lang {
        names: &["ini", "conf"],
        line_comments: &["#", ";"],
        comment_after: After::Space,
        block: None,
        literals: NULL_WORDS,
        any_case: true,
        key: KeyRule::Ini,
        ..BASE
    },
    Lang {
        names: &["html", "xml", "svg"],
        shape: Shape::Markup,
        line_comments: &[],
        block: Some(Block {
            open: "<!--",
            close: "-->",
            ..C_BLOCK
        }),
        strings: &[
            form("\"", "\"", Esc::None, Span::IfClosed),
            form("'", "'", Esc::None, Span::IfClosed),
        ],
        ..BASE
    },
    CSS,
    Lang {
        names: &["scss"],
        line_comments: &["//"],
        comment_after: After::NoColon,
        ..CSS
    },
    Lang {
        names: &["diff", "patch"],
        shape: Shape::Diff,
        ..BASE
    },
    Lang {
        names: &["dockerfile", "docker"],
        line_comments: &["#"],
        comment_after: After::Space,
        block: None,
        // `FROM … AS …`.
        keywords: &["as"],
        any_case: true,
        key: KeyRule::Docker(INSTRUCTIONS),
        ..BASE
    },
    Lang {
        names: &["powershell", "ps1"],
        line_comments: &["#"],
        comment_after: After::NoWord,
        block: Some(Block {
            open: "<#",
            close: "#>",
            ..C_BLOCK
        }),
        strings: &[
            form("@\"", "\"@", Esc::None, Span::ToLineStart),
            form("@'", "'@", Esc::None, Span::ToLineStart),
            form("\"", "\"", Esc::By('`'), Span::Line),
            form("'", "'", Esc::Doubled, Span::Line),
        ],
        keywords: POWERSHELL,
        literals: &["$false", "$null", "$true"],
        any_case: true,
        // `-Filter` is a parameter.
        member: &[".", "-"],
        key: KeyRule::Variable { scoped: true },
        word_rest: "-",
        ..BASE
    },
];
