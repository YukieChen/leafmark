//! Lightweight, zero-regex-overhead fenced code block syntax highlighter.
//! Emits strictly HTML-escaped text wrapped only in whitelisted `tok-*` spans.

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

fn push_span(out: &mut String, cls: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str(r#"<span class=""#);
    out.push_str(cls);
    out.push_str(r#"">"#);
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
    out.push_str("</span>");
}

fn push_escaped(out: &mut String, text: &str) {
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
    allow_single_quote: bool,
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
    allow_single_quote: false, // Rust uses 'a lifetimes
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
    allow_single_quote: true,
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
    allow_single_quote: true,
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
    allow_single_quote: true,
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
    allow_single_quote: true,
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
    allow_single_quote: true,
    allow_backtick: true,
    case_insensitive: true,
};

pub fn highlight_code_html(lang: &str, code: &str) -> String {
    match detect_lang(lang) {
        LangKind::Rust => highlight_generic(code, &RUST_SPEC),
        LangKind::Python => highlight_generic(code, &PYTHON_SPEC),
        LangKind::JsTs => highlight_generic(code, &JSTS_SPEC),
        LangKind::CFamily => highlight_generic(code, &CFAMILY_SPEC),
        LangKind::Shell => highlight_generic(code, &SHELL_SPEC),
        LangKind::Sql => highlight_generic(code, &SQL_SPEC),
        LangKind::Json => highlight_json(code),
        LangKind::Yaml => highlight_yaml(code),
        LangKind::Toml => highlight_toml(code),
        LangKind::Markup => highlight_markup(code),
        LangKind::Css => highlight_css(code),
        LangKind::Markdown => highlight_markdown_block(code),
        LangKind::Plain => escape_html(code),
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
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

fn highlight_generic(code: &str, spec: &LangSpec) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    let mut i = 0;

    while i < bytes.len() {
        // Line comment
        if let Some(prefix) = spec.line_comment {
            if code[i..].starts_with(prefix) {
                let end = code[i..].find('\n').map(|n| i + n).unwrap_or(bytes.len());
                push_span(&mut out, "tok-comment", &code[i..end]);
                i = end;
                continue;
            }
        }

        // Block comment
        if let Some((open, close)) = spec.block_comment {
            if code[i..].starts_with(open) {
                let after = i + open.len();
                let end = code[after..]
                    .find(close)
                    .map(|n| after + n + close.len())
                    .unwrap_or(bytes.len());
                push_span(&mut out, "tok-comment", &code[i..end]);
                i = end;
                continue;
            }
        }

        let b = bytes[i];

        // Strings
        if b == b'"'
            || (spec.allow_single_quote && b == b'\'')
            || (spec.allow_backtick && b == b'`')
        {
            let end = scan_quoted(bytes, i, b);
            push_span(&mut out, "tok-string", &code[i..end]);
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
            push_span(&mut out, "tok-number", &code[i..end]);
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
                push_span(&mut out, "tok-keyword", word);
            } else if word_in(word, spec.types, spec.case_insensitive) {
                push_span(&mut out, "tok-type", word);
            } else if end < bytes.len() && (bytes[end] == b'(' || bytes[end] == b'!') {
                push_span(&mut out, "tok-function", word);
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && !spec.case_insensitive
            {
                push_span(&mut out, "tok-type", word);
            } else {
                push_escaped(&mut out, word);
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
            push_span(&mut out, "tok-operator", &code[i..end]);
            i = end;
            continue;
        }

        // Advance one UTF-8 character safely
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(&mut out, &code[i..next]);
        i = next;
    }

    out
}

fn highlight_json(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    let mut i = 0;

    while i < bytes.len() {
        // Support JSONC comments
        if code[i..].starts_with("//") {
            let end = code[i..].find('\n').map(|n| i + n).unwrap_or(bytes.len());
            push_span(&mut out, "tok-comment", &code[i..end]);
            i = end;
            continue;
        }
        if code[i..].starts_with("/*") {
            let end = code[i + 2..]
                .find("*/")
                .map(|n| i + 2 + n + 2)
                .unwrap_or(bytes.len());
            push_span(&mut out, "tok-comment", &code[i..end]);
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
            let cls = if look < bytes.len() && bytes[look] == b':' {
                "tok-prop"
            } else {
                "tok-string"
            };
            push_span(&mut out, cls, &code[i..end]);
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
            push_span(&mut out, "tok-number", &code[i..end]);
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
                push_span(&mut out, "tok-keyword", word);
            } else {
                push_escaped(&mut out, word);
            }
            i = end;
            continue;
        }

        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(&mut out, &code[i..next]);
        i = next;
    }

    out
}

fn highlight_yaml(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            push_span(&mut out, "tok-comment", line);
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        push_escaped(&mut out, &line[..indent_len]);

        let rest = if let Some(after_dash) = trimmed.strip_prefix("- ") {
            push_span(&mut out, "tok-operator", "- ");
            after_dash
        } else {
            trimmed
        };

        if let Some(colon) = rest.find(':') {
            let key = &rest[..colon];
            let val = &rest[colon + 1..];
            if !key.is_empty() && !key.starts_with('"') && !key.starts_with('\'') {
                push_span(&mut out, "tok-prop", key);
                push_span(&mut out, "tok-operator", ":");
                highlight_config_value(&mut out, val);
                continue;
            }
        }
        highlight_config_value(&mut out, rest);
    }
    out
}

fn highlight_toml(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            push_span(&mut out, "tok-comment", line);
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        push_escaped(&mut out, &line[..indent_len]);

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            push_span(&mut out, "tok-type", trimmed);
            continue;
        }

        if let Some(eq) = trimmed.find('=') {
            let key = trimmed[..eq].trim_end();
            let ws_after_key = &trimmed[key.len()..eq];
            let val = &trimmed[eq + 1..];
            push_span(&mut out, "tok-prop", key);
            push_escaped(&mut out, ws_after_key);
            push_span(&mut out, "tok-operator", "=");
            highlight_config_value(&mut out, val);
            continue;
        }
        push_escaped(&mut out, trimmed);
    }
    out
}

fn highlight_config_value(out: &mut String, val: &str) {
    let bytes = val.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' {
            push_span(out, "tok-comment", &val[i..]);
            return;
        }
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(bytes, i, b);
            push_span(out, "tok-string", &val[i..end]);
            i = end;
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'.') {
                end += 1;
            }
            push_span(out, "tok-number", &val[i..end]);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = &val[i..end];
            if matches!(word, "true" | "false" | "null" | "yes" | "no") {
                push_span(out, "tok-keyword", word);
            } else {
                push_escaped(out, word);
            }
            i = end;
            continue;
        }
        let ch = val[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(out, &val[i..next]);
        i = next;
    }
}

fn highlight_markup(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    let mut i = 0;

    while i < bytes.len() {
        if code[i..].starts_with("<!--") {
            let end = code[i + 4..]
                .find("-->")
                .map(|n| i + 4 + n + 3)
                .unwrap_or(bytes.len());
            push_span(&mut out, "tok-comment", &code[i..end]);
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
            highlight_tag(&mut out, &code[i..end]);
            i = end;
            continue;
        }
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(&mut out, &code[i..next]);
        i = next;
    }

    out
}

fn highlight_tag(out: &mut String, tag: &str) {
    let bytes = tag.as_bytes();
    let mut i = 0;
    if bytes.is_empty() {
        return;
    }
    if bytes[i] == b'<' {
        let mut end = i + 1;
        if end < bytes.len() && (bytes[end] == b'/' || bytes[end] == b'!' || bytes[end] == b'?') {
            end += 1;
        }
        push_escaped(out, &tag[i..end]);
        i = end;
    }
    let name_start = i;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && bytes[i] != b'>'
        && bytes[i] != b'/'
    {
        i += 1;
    }
    if i > name_start {
        push_span(out, "tok-tag", &tag[name_start..i]);
    }
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(bytes, i, b);
            push_span(out, "tok-string", &tag[i..end]);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b':' {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || matches!(bytes[end], b'-' | b'_' | b':' | b'.'))
            {
                end += 1;
            }
            push_span(out, "tok-attr", &tag[i..end]);
            i = end;
            continue;
        }
        let ch = tag[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(out, &tag[i..next]);
        i = next;
    }
}

fn highlight_css(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    let mut i = 0;

    while i < bytes.len() {
        if code[i..].starts_with("/*") {
            let end = code[i + 2..]
                .find("*/")
                .map(|n| i + 2 + n + 2)
                .unwrap_or(bytes.len());
            push_span(&mut out, "tok-comment", &code[i..end]);
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let end = scan_quoted(bytes, i, b);
            push_span(&mut out, "tok-string", &code[i..end]);
            i = end;
            continue;
        }
        if b == b'#' {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                end += 1;
            }
            push_span(&mut out, "tok-number", &code[i..end]);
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
            push_span(&mut out, "tok-number", &code[i..end]);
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
            let word = &code[i..end];
            if look < bytes.len() && bytes[look] == b':' {
                push_span(&mut out, "tok-prop", word);
            } else {
                push_escaped(&mut out, word);
            }
            i = end;
            continue;
        }
        let ch = code[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push_escaped(&mut out, &code[i..next]);
        i = next;
    }
    out
}

fn highlight_markdown_block(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + code.len() / 2);
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            push_span(&mut out, "tok-keyword", line);
        } else if trimmed.starts_with('>') {
            push_span(&mut out, "tok-comment", line);
        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            let indent = &line[..line.len() - trimmed.len()];
            push_escaped(&mut out, indent);
            push_span(&mut out, "tok-operator", &trimmed[..2]);
            push_escaped(&mut out, &trimmed[2..]);
        } else {
            push_escaped(&mut out, line);
        }
    }
    out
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
}
