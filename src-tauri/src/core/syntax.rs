//! Lightweight, zero-regex-overhead fenced code block syntax highlighter.
//! Produces structured `HighlightToken` slices via `tokenize_code()` as the single source of truth;
//! `highlight_code_html()` renders strictly HTML-escaped text wrapped only in whitelisted `tok-*` spans.

/// All CSS classes emitted by this highlighter (and permitted by ammonia's attribute filter).
pub const ALLOWED_TOK_CLASSES: &[&str] = &[
    "tok-comment",
    "tok-string",
    "tok-keyword",
    "tok-function",
    "tok-number",
    "tok-type",
    "tok-variable",
    "tok-operator",
    "tok-tag",
    "tok-attr",
    "tok-prop",
];

pub fn is_allowed_tok_class(class_name: &str) -> bool {
    ALLOWED_TOK_CLASSES.contains(&class_name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Comment,
    String,
    Keyword,
    Function,
    Number,
    Type,
    Variable,
    Operator,
    Tag,
    Attribute,
    Property,
    Punctuation,
}

impl TokenKind {
    pub fn css_class(self) -> Option<&'static str> {
        match self {
            TokenKind::Plain | TokenKind::Punctuation => None,
            TokenKind::Comment => Some("tok-comment"),
            TokenKind::String => Some("tok-string"),
            TokenKind::Keyword => Some("tok-keyword"),
            TokenKind::Function => Some("tok-function"),
            TokenKind::Number => Some("tok-number"),
            TokenKind::Type => Some("tok-type"),
            TokenKind::Variable => Some("tok-variable"),
            TokenKind::Operator => Some("tok-operator"),
            TokenKind::Tag => Some("tok-tag"),
            TokenKind::Attribute => Some("tok-attr"),
            TokenKind::Property => Some("tok-prop"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightToken<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

struct TokenBuf<'a> {
    code: &'a str,
    tokens: Vec<HighlightToken<'a>>,
    plain_start: Option<usize>,
}

impl<'a> TokenBuf<'a> {
    fn new(code: &'a str) -> Self {
        Self {
            code,
            tokens: Vec::with_capacity(code.len() / 6 + 1),
            plain_start: None,
        }
    }

    fn flush_plain(&mut self, end: usize) {
        if let Some(start) = self.plain_start.take() {
            if start < end {
                self.tokens.push(HighlightToken {
                    kind: TokenKind::Plain,
                    text: &self.code[start..end],
                });
            }
        }
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        if start >= end {
            return;
        }
        if kind == TokenKind::Plain {
            if self.plain_start.is_none() {
                self.plain_start = Some(start);
            }
            return;
        }
        self.flush_plain(start);
        self.tokens.push(HighlightToken {
            kind,
            text: &self.code[start..end],
        });
    }

    fn push_plain_slice(&mut self, start: usize, end: usize) {
        self.push(TokenKind::Plain, start, end);
    }

    fn push_split_plain(&mut self, start: usize, end: usize) {
        self.flush_plain(start);
        if start < end {
            self.tokens.push(HighlightToken {
                kind: TokenKind::Plain,
                text: &self.code[start..end],
            });
        }
    }

    fn finish(mut self) -> Vec<HighlightToken<'a>> {
        self.flush_plain(self.code.len());
        self.tokens
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LangKind {
    Rust,
    Python,
    JsTs,
    CFamily,
    Json,
    Yaml,
    Toml,
    Shell,
    Markup,
    Css,
    Sql,
    Markdown,
    Plain,
}

fn detect_lang(raw_lang: &str) -> LangKind {
    let token = raw_lang
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match token.as_str() {
        "rs" | "rust" => LangKind::Rust,
        "py" | "python" | "py3" => LangKind::Python,
        "js" | "jsx" | "mjs" | "cjs" | "javascript" | "ts" | "tsx" | "mts" | "cts"
        | "typescript" => LangKind::JsTs,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hxx" | "cs" | "csharp" => LangKind::CFamily,
        "json" | "jsonc" | "json5" => LangKind::Json,
        "yaml" | "yml" => LangKind::Yaml,
        "toml" => LangKind::Toml,
        "sh" | "bash" | "zsh" | "shell" | "console" => LangKind::Shell,
        "html" | "htm" | "xml" | "svg" | "xhtml" => LangKind::Markup,
        "css" | "scss" | "less" => LangKind::Css,
        "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => LangKind::Sql,
        "md" | "markdown" | "gfm" => LangKind::Markdown,
        _ => LangKind::Plain,
    }
}

struct LangSpec {
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    line_comment: Option<&'static str>,
    block_comment: Option<(&'static str, &'static str)>,
    nested_block_comment: bool,
    allow_single_quote: bool,
    allow_rust_char: bool,
    allow_rust_raw_string: bool,
    allow_python_strings: bool,
    allow_backtick: bool,
    case_insensitive: bool,
}

const RUST_SPEC: LangSpec = LangSpec {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
        "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
        "trait", "true", "type", "unsafe", "use", "where", "while",
    ],
    types: &[
        "bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32",
        "u64", "u128", "usize", "f32", "f64", "String", "Vec", "Option", "Result", "Box", "Rc",
        "Arc", "HashMap", "HashSet", "BTreeMap", "Cow", "Path", "PathBuf", "Some", "None", "Ok",
        "Err",
    ],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    nested_block_comment: true,
    allow_single_quote: false, // Rust uses 'a lifetimes
    allow_rust_char: true,
    allow_rust_raw_string: true,
    allow_python_strings: false,
    allow_backtick: false,
    case_insensitive: false,
};

const PYTHON_SPEC: LangSpec = LangSpec {
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
        "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
        "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
        "with", "yield", "True", "False", "None",
    ],
    types: &[
        "int", "float", "str", "bytes", "bool", "list", "dict", "set", "tuple", "object",
        "Optional", "List", "Dict", "Set", "Tuple", "Any", "Self",
    ],
    line_comment: Some("#"),
    block_comment: None,
    nested_block_comment: false,
    allow_single_quote: true,
    allow_rust_char: false,
    allow_rust_raw_string: false,
    allow_python_strings: true,
    allow_backtick: false,
    case_insensitive: false,
};

const JSTS_SPEC: LangSpec = LangSpec {
    keywords: &[
        "as", "async", "await", "break", "case", "catch", "class", "const", "continue",
        "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false",
        "finally", "for", "from", "function", "if", "implements", "import", "in", "instanceof",
        "interface", "let", "new", "null", "of", "package", "private", "protected", "public",
        "readonly", "return", "static", "super", "switch", "this", "throw", "true", "try",
        "type", "typeof", "undefined", "var", "void", "while", "with", "yield",
    ],
    types: &[
        "string", "number", "boolean", "symbol", "bigint", "any", "unknown", "never", "object",
        "Array", "Map", "Set", "Promise", "Record", "Date", "RegExp", "Error", "HTMLElement",
    ],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    nested_block_comment: false,
    allow_single_quote: true,
    allow_rust_char: false,
    allow_rust_raw_string: false,
    allow_python_strings: false,
    allow_backtick: true,
    case_insensitive: false,
};

const CFAMILY_SPEC: LangSpec = LangSpec {
    keywords: &[
        "auto", "break", "case", "catch", "class", "const", "constexpr", "continue", "default",
        "delete", "do", "else", "enum", "explicit", "extern", "false", "finally", "for",
        "foreach", "friend", "goto", "if", "inline", "interface", "internal", "lock",
        "namespace", "new", "null", "nullptr", "operator", "out", "override", "private",
        "protected", "public", "readonly", "ref", "return", "sealed", "sizeof", "static",
        "struct", "switch", "template", "this", "throw", "true", "try", "typedef", "typename",
        "union", "unsigned", "using", "virtual", "volatile", "while",
    ],
    types: &[
        "void", "bool", "char", "short", "int", "long", "float", "double", "size_t", "uint8_t",
        "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t", "string",
        "object", "decimal", "var", "std",
    ],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    nested_block_comment: false,
    allow_single_quote: true,
    allow_rust_char: false,
    allow_rust_raw_string: false,
    allow_python_strings: false,
    allow_backtick: false,
    case_insensitive: false,
};

const SHELL_SPEC: LangSpec = LangSpec {
    keywords: &[
        "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
        "esac", "in", "function", "select", "return", "exit", "export", "local", "readonly",
        "unset", "source", "true", "false", "echo", "cd", "ls", "grep", "awk", "sed", "cat",
    ],
    types: &[],
    line_comment: Some("#"),
    block_comment: None,
    nested_block_comment: false,
    allow_single_quote: true,
    allow_rust_char: false,
    allow_rust_raw_string: false,
    allow_python_strings: false,
    allow_backtick: true,
    case_insensitive: false,
};

const SQL_SPEC: LangSpec = LangSpec {
    keywords: &[
        "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
        "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "JOIN", "INNER", "LEFT", "RIGHT",
        "FULL", "OUTER", "ON", "AS", "AND", "OR", "NOT", "NULL", "IS", "IN", "LIKE", "BETWEEN",
        "ORDER", "BY", "GROUP", "HAVING", "LIMIT", "OFFSET", "DISTINCT", "UNION", "ALL",
        "CASE", "WHEN", "THEN", "ELSE", "END", "PRIMARY", "KEY", "FOREIGN", "REFERENCES",
        "DEFAULT", "UNIQUE", "CHECK", "ASC", "DESC", "EXISTS", "COUNT", "SUM", "AVG", "MIN",
        "MAX", "TRUE", "FALSE",
    ],
    types: &[
        "INT", "INTEGER", "BIGINT", "SMALLINT", "TEXT", "VARCHAR", "CHAR", "BOOLEAN", "BOOL",
        "FLOAT", "DOUBLE", "DECIMAL", "NUMERIC", "DATE", "TIMESTAMP", "BLOB", "JSON", "JSONB",
        "UUID",
    ],
    line_comment: Some("--"),
    block_comment: Some(("/*", "*/")),
    nested_block_comment: false,
    allow_single_quote: true,
    allow_rust_char: false,
    allow_rust_raw_string: false,
    allow_python_strings: false,
    allow_backtick: true,
    case_insensitive: true,
};

pub fn tokenize_code<'a>(language: &str, code: &'a str) -> Vec<HighlightToken<'a>> {
    match detect_lang(language) {
        LangKind::Rust => tokenize_generic(code, &RUST_SPEC),
        LangKind::Python => tokenize_generic(code, &PYTHON_SPEC),
        LangKind::JsTs => tokenize_generic(code, &JSTS_SPEC),
        LangKind::CFamily => tokenize_generic(code, &CFAMILY_SPEC),
        LangKind::Shell => tokenize_generic(code, &SHELL_SPEC),
        LangKind::Sql => tokenize_generic(code, &SQL_SPEC),
        LangKind::Json => tokenize_json(code),
        LangKind::Yaml => tokenize_yaml(code),
        LangKind::Toml => tokenize_toml(code),
        LangKind::Markup => tokenize_markup(code),
        LangKind::Css => tokenize_css(code),
        LangKind::Markdown => tokenize_markdown_block(code),
        LangKind::Plain => {
            if code.is_empty() {
                Vec::new()
            } else {
                vec![HighlightToken {
                    kind: TokenKind::Plain,
                    text: code,
                }]
            }
        }
    }
}

pub fn highlight_code_html(lang: &str, code: &str) -> String {
    highlight_code_html_with_prefix(lang, code, "")
}

pub(super) fn highlight_code_html_with_prefix(lang: &str, code: &str, prefix: &str) -> String {
    let tokens = tokenize_code(lang, code);
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    for token in tokens {
        if token.text.is_empty() {
            continue;
        }
        if let Some(cls) = token.kind.css_class() {
            out.push_str(r#"<span class=""#);
            out.push_str(prefix);
            out.push_str(cls);
            out.push_str(r#"">"#);
            out.push_str(&escape_html(token.text));
            out.push_str("</span>");
        } else {
            out.push_str(&escape_html(token.text));
        }
    }
    out
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn is_pascal_case(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

fn word_in(word: &str, list: &[&str], case_insensitive: bool) -> bool {
    if case_insensitive {
        list.iter().any(|item| item.eq_ignore_ascii_case(word))
    } else {
        list.contains(&word)
    }
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_triple_quoted(bytes: &[u8], quote_start: usize, quote: u8) -> usize {
    let mut i = quote_start + 3;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == quote && i + 2 < bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote {
            return i + 3;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_rust_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    if bytes.get(pos) == Some(&b'b') {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'r') {
        return None;
    }
    pos += 1;
    let mut hashes = 0usize;
    while pos < bytes.len() && bytes[pos] == b'#' {
        hashes += 1;
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'"') {
        return None;
    }
    let mut i = pos + 1;
    while i < bytes.len() {
        if bytes[i] == b'"' && i + hashes < bytes.len() {
            let mut matched = true;
            for h in 1..=hashes {
                if bytes[i + h] != b'#' {
                    matched = false;
                    break;
                }
            }
            if matched {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

fn scan_nested_block_comment(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    let mut depth = 1usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
            continue;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_rust_char(code: &str, start: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let next_idx = start + 1;
    let next_b = *bytes.get(next_idx)?;
    if next_b == b'\\' {
        let mut i = next_idx + 1;
        let esc = *bytes.get(i)?;
        if matches!(esc, b'n' | b'r' | b't' | b'\\' | b'\'' | b'"' | b'0') {
            i += 1;
            return (bytes.get(i) == Some(&b'\'')).then_some(i + 1);
        }
        if esc == b'x' {
            i += 1;
            if i + 2 < bytes.len()
                && bytes[i].is_ascii_hexdigit()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2] == b'\''
            {
                return Some(i + 3);
            }
            return None;
        }
        if esc == b'u' && bytes.get(i + 1) == Some(&b'{') {
            i += 2;
            let digits_start = i;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() && i - digits_start <= 6 {
                i += 1;
            }
            if i > digits_start
                && bytes.get(i) == Some(&b'}')
                && bytes.get(i + 1) == Some(&b'\'')
            {
                return Some(i + 2);
            }
            return None;
        }
        return None;
    }

    let ch = code[next_idx..].chars().next()?;
    if ch == '\'' || ch == '\n' {
        return None;
    }
    let close_idx = next_idx + ch.len_utf8();
    (bytes.get(close_idx) == Some(&b'\'')).then_some(close_idx + 1)
}

fn scan_python_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    // Optional prefix: r/f/b/u (or 2-char combos like rb, rf, br, fr)
    while pos < bytes.len()
        && pos - start < 2
        && matches!(
            bytes[pos].to_ascii_lowercase(),
            b'r' | b'f' | b'b' | b'u'
        )
    {
        pos += 1;
    }
    let quote = *bytes.get(pos)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    // Triple-quoted multiline string
    if pos + 2 < bytes.len() && bytes[pos + 1] == quote && bytes[pos + 2] == quote {
        return Some(scan_triple_quoted(bytes, pos, quote));
    }
    // Only handle prefixed single/double quotes here; unprefixed handled by generic branch
    if pos > start {
        return Some(scan_quoted(bytes, pos, quote));
    }
    None
}

fn tokenize_generic<'a>(code: &'a str, spec: &LangSpec) -> Vec<HighlightToken<'a>> {
    let bytes = code.as_bytes();
    let mut buf = TokenBuf::new(code);
    let mut i = 0;

    while i < bytes.len() {
        // Line comment
        if let Some(prefix) = spec.line_comment {
            if code[i..].starts_with(prefix) {
                let end = code[i..].find('\n').map(|n| i + n).unwrap_or(bytes.len());
                buf.push(TokenKind::Comment, i, end);
                i = end;
                continue;
            }
        }

        // Block comment
        if let Some((open, close)) = spec.block_comment {
            if code[i..].starts_with(open) {
                let end = if spec.nested_block_comment {
                    scan_nested_block_comment(bytes, i)
                } else {
                    let after = i + open.len();
                    code[after..]
                        .find(close)
                        .map(|n| after + n + close.len())
                        .unwrap_or(bytes.len())
                };
                buf.push(TokenKind::Comment, i, end);
                i = end;
                continue;
            }
        }

        let b = bytes[i];

        // Rust raw strings (r"...", r#"..."#, r##"..."##, br"...")
        if spec.allow_rust_raw_string && (b == b'r' || b == b'b') {
            if let Some(end) = scan_rust_raw_string(bytes, i) {
                buf.push(TokenKind::String, i, end);
                i = end;
                continue;
            }
        }

        // Python triple-quoted & prefixed strings
        if spec.allow_python_strings {
            if let Some(end) = scan_python_string(bytes, i) {
                buf.push(TokenKind::String, i, end);
                i = end;
                continue;
            }
        }

        // Rust char literal (without swallowing lifetimes like 'a / 'static)
        if spec.allow_rust_char && b == b'\'' {
            if let Some(end) = scan_rust_char(code, i) {
                buf.push(TokenKind::String, i, end);
                i = end;
                continue;
            }
        }

        // Standard strings
        if b == b'"'
            || (spec.allow_single_quote && b == b'\'')
            || (spec.allow_backtick && b == b'`')
        {
            let end = scan_quoted(bytes, i, b);
            buf.push(TokenKind::String, i, end);
            i = end;
            continue;
        }

        // Numbers
        if b.is_ascii_digit() {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'.' || bytes[end] == b'_')
            {
                end += 1;
            }
            buf.push(TokenKind::Number, i, end);
            i = end;
            continue;
        }

        // Identifiers / keywords / types / function calls
        if is_ident_start(b) {
            let mut end = i + 1;
            while end < bytes.len() && is_ident_continue(bytes[end]) {
                end += 1;
            }
            let word = &code[i..end];
            if word_in(word, spec.keywords, spec.case_insensitive) {
                buf.push(TokenKind::Keyword, i, end);
            } else if word_in(word, spec.types, spec.case_insensitive) {
                buf.push(TokenKind::Type, i, end);
            } else if end < bytes.len() && (bytes[end] == b'(' || bytes[end] == b'!') {
                buf.push(TokenKind::Function, i, end);
            } else if is_pascal_case(word) && !spec.case_insensitive {
                buf.push(TokenKind::Type, i, end);
            } else {
                // Keep ALL_CAPS constants and plain identifiers as distinct Plain tokens
                buf.push_split_plain(i, end);
            }
            i = end;
            continue;
        }

        // Operators
        if matches!(
            b,
            b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^'
                | b'~' | b'?'
        ) {
            let mut end = i + 1;
            while end < bytes.len()
                && matches!(
                    bytes[end],
                    b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'!' | b'<' | b'>' | b'&' | b'|'
                        | b'^'
                )
            {
                end += 1;
            }
            buf.push(TokenKind::Operator, i, end);
            i = end;
            continue;
        }

        // Advance one UTF-8 character safely
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }

    buf.finish()
}

fn tokenize_json<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let bytes = code.as_bytes();
    let mut buf = TokenBuf::new(code);
    let mut i = 0;

    while i < bytes.len() {
        if code[i..].starts_with("//") {
            let end = code[i..].find('\n').map(|n| i + n).unwrap_or(bytes.len());
            buf.push(TokenKind::Comment, i, end);
            i = end;
            continue;
        }
        if code[i..].starts_with("/*") {
            let end = code[i + 2..]
                .find("*/")
                .map(|n| i + 2 + n + 2)
                .unwrap_or(bytes.len());
            buf.push(TokenKind::Comment, i, end);
            i = end;
            continue;
        }

        let b = bytes[i];
        if b == b'"' {
            let end = scan_quoted(bytes, i, b'"');
            let mut look = end;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let kind = if look < bytes.len() && bytes[look] == b':' {
                TokenKind::Property
            } else {
                TokenKind::String
            };
            buf.push(kind, i, end);
            i = end;
            continue;
        }

        if b.is_ascii_digit() || (b == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit()
                    || matches!(bytes[end], b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                end += 1;
            }
            buf.push(TokenKind::Number, i, end);
            i = end;
            continue;
        }

        if b.is_ascii_alphabetic() {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            let word = &code[i..end];
            if matches!(word, "true" | "false" | "null") {
                buf.push(TokenKind::Keyword, i, end);
            } else {
                buf.push_plain_slice(i, end);
            }
            i = end;
            continue;
        }

        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }

    buf.finish()
}

fn tokenize_yaml<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let mut buf = TokenBuf::new(code);
    let mut line_start = 0;

    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            buf.push_plain_slice(line_start - 1, line_start);
        }
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            buf.push(TokenKind::Comment, line_start, line_end);
            line_start = line_end + 1;
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        buf.push_plain_slice(line_start, line_start + indent_len);

        let mut rest_start = line_start + indent_len;
        let rest = if let Some(after_dash) = trimmed.strip_prefix("- ") {
            buf.push(TokenKind::Operator, rest_start, rest_start + 2);
            rest_start += 2;
            after_dash
        } else {
            trimmed
        };

        if let Some(colon) = rest.find(':') {
            let key = &rest[..colon];
            if !key.is_empty() && !key.starts_with('"') && !key.starts_with('\'') {
                buf.push(TokenKind::Property, rest_start, rest_start + colon);
                buf.push(TokenKind::Operator, rest_start + colon, rest_start + colon + 1);
                tokenize_config_value(&mut buf, rest_start + colon + 1, line_end);
                line_start = line_end + 1;
                continue;
            }
        }
        tokenize_config_value(&mut buf, rest_start, line_end);
        line_start = line_end + 1;
    }
    buf.finish()
}

fn tokenize_toml<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let mut buf = TokenBuf::new(code);
    let mut line_start = 0;

    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            buf.push_plain_slice(line_start - 1, line_start);
        }
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            buf.push(TokenKind::Comment, line_start, line_end);
            line_start = line_end + 1;
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        buf.push_plain_slice(line_start, line_start + indent_len);
        let content_start = line_start + indent_len;

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            buf.push(TokenKind::Type, content_start, line_end);
            line_start = line_end + 1;
            continue;
        }

        if let Some(eq) = trimmed.find('=') {
            let key = trimmed[..eq].trim_end();
            buf.push(TokenKind::Property, content_start, content_start + key.len());
            buf.push_plain_slice(content_start + key.len(), content_start + eq);
            buf.push(TokenKind::Operator, content_start + eq, content_start + eq + 1);
            tokenize_config_value(&mut buf, content_start + eq + 1, line_end);
            line_start = line_end + 1;
            continue;
        }
        buf.push_plain_slice(content_start, line_end);
        line_start = line_end + 1;
    }
    buf.finish()
}

fn tokenize_config_value<'a>(buf: &mut TokenBuf<'a>, start: usize, end_limit: usize) {
    let code = buf.code;
    let bytes = code.as_bytes();
    let mut i = start;
    while i < end_limit {
        let b = bytes[i];
        if b == b'#' {
            buf.push(TokenKind::Comment, i, end_limit);
            return;
        }
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(&bytes[..end_limit], i, b);
            buf.push(TokenKind::String, i, end);
            i = end;
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'-' && i + 1 < end_limit && bytes[i + 1].is_ascii_digit())
        {
            let mut end = i + 1;
            while end < end_limit && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'.') {
                end += 1;
            }
            buf.push(TokenKind::Number, i, end);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let mut end = i + 1;
            while end < end_limit && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = &code[i..end];
            if matches!(word, "true" | "false" | "null" | "yes" | "no") {
                buf.push(TokenKind::Keyword, i, end);
            } else {
                buf.push_plain_slice(i, end);
            }
            i = end;
            continue;
        }
        let ch = code[i..end_limit].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }
}

fn tokenize_markup<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let bytes = code.as_bytes();
    let mut buf = TokenBuf::new(code);
    let mut i = 0;

    while i < bytes.len() {
        if code[i..].starts_with("<!--") {
            let end = code[i + 4..]
                .find("-->")
                .map(|n| i + 4 + n + 3)
                .unwrap_or(bytes.len());
            buf.push(TokenKind::Comment, i, end);
            i = end;
            continue;
        }
        if bytes[i] == b'<' {
            let mut end = i + 1;
            let mut in_quote: Option<u8> = None;
            while end < bytes.len() {
                let b = bytes[end];
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'>' {
                    end += 1;
                    break;
                }
                end += 1;
            }
            tokenize_tag(&mut buf, i, end);
            i = end;
            continue;
        }
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }

    buf.finish()
}

fn tokenize_tag<'a>(buf: &mut TokenBuf<'a>, start: usize, end_limit: usize) {
    let code = buf.code;
    let bytes = code.as_bytes();
    let mut i = start;
    if i >= end_limit {
        return;
    }
    if bytes[i] == b'<' {
        let mut end = i + 1;
        if end < end_limit && (bytes[end] == b'/' || bytes[end] == b'!' || bytes[end] == b'?') {
            end += 1;
        }
        buf.push_plain_slice(i, end);
        i = end;
    }
    let name_start = i;
    while i < end_limit
        && !bytes[i].is_ascii_whitespace()
        && bytes[i] != b'>'
        && bytes[i] != b'/'
    {
        i += 1;
    }
    if i > name_start {
        buf.push(TokenKind::Tag, name_start, i);
    }
    while i < end_limit {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(&bytes[..end_limit], i, b);
            buf.push(TokenKind::String, i, end);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b':' {
            let mut end = i + 1;
            while end < end_limit
                && (bytes[end].is_ascii_alphanumeric()
                    || matches!(bytes[end], b'-' | b'_' | b':' | b'.'))
            {
                end += 1;
            }
            buf.push(TokenKind::Attribute, i, end);
            i = end;
            continue;
        }
        let ch = code[i..end_limit].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }
}

fn tokenize_css<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let bytes = code.as_bytes();
    let mut buf = TokenBuf::new(code);
    let mut i = 0;

    while i < bytes.len() {
        if code[i..].starts_with("/*") {
            let end = code[i + 2..]
                .find("*/")
                .map(|n| i + 2 + n + 2)
                .unwrap_or(bytes.len());
            buf.push(TokenKind::Comment, i, end);
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(bytes, i, b);
            buf.push(TokenKind::String, i, end);
            i = end;
            continue;
        }
        if b == b'#' {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                end += 1;
            }
            buf.push(TokenKind::Number, i, end);
            i = end;
            continue;
        }
        if b.is_ascii_digit() {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'.' || bytes[end] == b'%')
            {
                end += 1;
            }
            buf.push(TokenKind::Number, i, end);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'-' {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
            {
                end += 1;
            }
            let mut look = end;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && bytes[look] == b':' {
                buf.push(TokenKind::Property, i, end);
            } else {
                buf.push_plain_slice(i, end);
            }
            i = end;
            continue;
        }
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        buf.push_plain_slice(i, next);
        i = next;
    }
    buf.finish()
}

fn tokenize_markdown_block<'a>(code: &'a str) -> Vec<HighlightToken<'a>> {
    let mut buf = TokenBuf::new(code);
    let mut line_start = 0;
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            buf.push_plain_slice(line_start - 1, line_start);
        }
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            buf.push(TokenKind::Keyword, line_start, line_end);
        } else if trimmed.starts_with('>') {
            buf.push(TokenKind::Comment, line_start, line_end);
        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            let indent = line.len() - trimmed.len();
            buf.push_plain_slice(line_start, line_start + indent);
            buf.push(TokenKind::Operator, line_start + indent, line_start + indent + 2);
            buf.push_plain_slice(line_start + indent + 2, line_end);
        } else {
            buf.push_plain_slice(line_start, line_end);
        }
        line_start = line_end + 1;
    }
    buf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_code_and_escapes_html() {
        let code = "fn main() {\n    // <script>alert(1)</script>\n    let x: usize = 42;\n    println!(\"<b>hi</b>\");\n}";
        let html = highlight_code_html("rust", code);

        assert!(html.contains(r#"<span class="tok-keyword">fn</span>"#));
        assert!(html.contains(r#"<span class="tok-function">main</span>"#));
        assert!(html.contains(r#"<span class="tok-comment">// &lt;script&gt;alert(1)&lt;/script&gt;</span>"#));
        assert!(html.contains(r#"<span class="tok-type">usize</span>"#));
        assert!(html.contains(r#"<span class="tok-number">42</span>"#));
        assert!(html.contains(r#"<span class="tok-string">&quot;&lt;b&gt;hi&lt;/b&gt;&quot;</span>"#));
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn highlights_python_js_json_yaml_html_sql() {
        let py = highlight_code_html("python", "def hello(name):\n    # greet\n    return \"hi\"");
        assert!(py.contains(r#"<span class="tok-keyword">def</span>"#));
        assert!(py.contains(r#"<span class="tok-comment"># greet</span>"#));
        assert!(py.contains(r#"<span class="tok-string">&quot;hi&quot;</span>"#));

        let js = highlight_code_html("ts", "const count: number = 10;");
        assert!(js.contains(r#"<span class="tok-keyword">const</span>"#));
        assert!(js.contains(r#"<span class="tok-type">number</span>"#));
        assert!(js.contains(r#"<span class="tok-number">10</span>"#));

        let json = highlight_code_html("json", r#"{"key": "val", "num": 3, "ok": true}"#);
        assert!(json.contains(r#"<span class="tok-prop">&quot;key&quot;</span>"#));
        assert!(json.contains(r#"<span class="tok-string">&quot;val&quot;</span>"#));
        assert!(json.contains(r#"<span class="tok-number">3</span>"#));
        assert!(json.contains(r#"<span class="tok-keyword">true</span>"#));

        let yaml = highlight_code_html("yaml", "name: leafmark\nenabled: true\n# comment");
        assert!(yaml.contains(r#"<span class="tok-prop">name</span>"#));
        assert!(yaml.contains(r#"<span class="tok-keyword">true</span>"#));
        assert!(yaml.contains(r#"<span class="tok-comment"># comment</span>"#));

        let html = highlight_code_html("html", r#"<div class="box">hi</div>"#);
        assert!(html.contains(r#"<span class="tok-tag">div</span>"#));
        assert!(html.contains(r#"<span class="tok-attr">class</span>"#));
        assert!(html.contains(r#"<span class="tok-string">&quot;box&quot;</span>"#));

        let sql = highlight_code_html("sql", "select id from users where id = 1 -- filter");
        assert!(sql.contains(r#"<span class="tok-keyword">select</span>"#));
        assert!(sql.contains(r#"<span class="tok-number">1</span>"#));
        assert!(sql.contains(r#"<span class="tok-comment">-- filter</span>"#));
    }

    #[test]
    fn unknown_language_returns_escaped_plain_text() {
        let out = highlight_code_html("brainfuck", "<div>&\"'</div>");
        assert_eq!(out, "&lt;div&gt;&amp;&quot;&#39;&lt;/div&gt;");
    }

    #[test]
    fn tokenizes_rust_raw_strings_nested_comments_and_char_literals_vs_lifetimes() {
        let code = concat!(
            "let s1 = r\"a\\b\";\n",
            "let s2 = r#\"hello \"world\"\"#;\n",
            "let s3 = r##\"foo \"# bar\"##;\n",
            "/* outer /* inner */ still comment */ let after = 1;\n",
            "let c1 = 'a'; let c2 = '\\n'; let c3 = '\\'';\n",
            "fn f<'a, 'static>(x: &'a str) -> &'static str { x }\n",
        );
        let tokens = tokenize_code("rust", code);
        let reconstructed: String = tokens.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed, code);

        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "r\"a\\b\"" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "r#\"hello \"world\"\"#" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "r##\"foo \"# bar\"##" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Comment, text: "/* outer /* inner */ still comment */" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Keyword, text: "let" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "'a'" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "'\\n'" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "'\\''" }));
        // Lifetimes must NOT be swallowed as char literals / strings
        assert!(!tokens.iter().any(|t| t.kind == TokenKind::String && t.text.contains("static")));
        assert!(!tokens.iter().any(|t| t.kind == TokenKind::String && t.text == "'a, '"));
    }

    #[test]
    fn tokenizes_python_triple_quoted_strings_with_prefixes() {
        let code = concat!(
            "a = \"\"\"line1\nline2\"\"\"\n",
            "b = '''single\nline'''\n",
            "c = r\"\"\"raw\n\"\"\"\n",
            "d = f'''{x}'''\n",
            "e = b\"\"\"bytes\"\"\"\n",
            "g = u\"\"\"uni\"\"\"\n",
        );
        let tokens = tokenize_code("python", code);
        let reconstructed: String = tokens.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed, code);

        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "\"\"\"line1\nline2\"\"\"" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "'''single\nline'''" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "r\"\"\"raw\n\"\"\"" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "f'''{x}'''" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "b\"\"\"bytes\"\"\"" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::String, text: "u\"\"\"uni\"\"\"" }));
    }

    #[test]
    fn does_not_classify_all_caps_constants_as_types() {
        let code = "const MAX_SIZE: usize = HTTP_OK; let x: MyStruct = FooBar;";
        let tokens = tokenize_code("rust", code);

        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Plain, text: "MAX_SIZE" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Plain, text: "HTTP_OK" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Type, text: "usize" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Type, text: "MyStruct" }));
        assert!(tokens.contains(&HighlightToken { kind: TokenKind::Type, text: "FooBar" }));

        let html = highlight_code_html("rust", code);
        assert!(!html.contains(r#"<span class="tok-type">MAX_SIZE</span>"#));
        assert!(!html.contains(r#"<span class="tok-type">HTTP_OK</span>"#));
        assert!(html.contains(r#"<span class="tok-type">MyStruct</span>"#));
        assert!(html.contains(r#"<span class="tok-type">FooBar</span>"#));
    }

    #[test]
    fn highlight_code_html_matches_tokenize_code_output() {
        let code = "let x = \"<b>&'</b>\";";
        let html = highlight_code_html("rust", code);
        assert_eq!(
            html,
            r#"<span class="tok-keyword">let</span> x <span class="tok-operator">=</span> <span class="tok-string">&quot;&lt;b&gt;&amp;&#39;&lt;/b&gt;&quot;</span>;"#
        );
    }
}
