//! MM0 specification text: statements, declaration identities, flattening, and math terms.
//!
//! The lexer and statement grammar follow the pinned upstream `mm0.md`.
//! The math parser mirrors the precedence algorithm of the pinned `mm0-c` parser.
//! It inserts no coercions and checks no sorts. The pinned checker does both.

use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// The largest specification or theory file that this profile reads.
pub(super) const MAX_SPEC_BYTES: usize = 16 << 20;
/// Precedence of a term application in the MM0 grammar.
const APPLICATION: u32 = 1024;
/// The `max` precedence.
const MAX_PRECEDENCE: u32 = u32::MAX;
/// The deepest math term or definition unfolding that this profile evaluates.
const MAX_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token {
    Symbol(u8),
    Ident(String),
    Number(String),
    /// Math string content with each whitespace run collapsed to one space.
    Math(String),
    /// A quoted string. Only `import` statements before flattening use it.
    Text(String),
}

impl Token {
    fn render(&self) -> String {
        match self {
            Self::Symbol(symbol) => char::from(*symbol).to_string(),
            Self::Ident(text) | Self::Number(text) => text.clone(),
            Self::Math(text) => format!("$ {text} $"),
            Self::Text(text) => format!("\"{text}\""),
        }
    }
}

#[derive(Debug, Clone)]
struct Lexeme {
    token: Token,
    start: usize,
    end: usize,
}

fn identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn identifier_rest(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn collapse(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

fn lex(text: &str) -> Result<Vec<Lexeme>> {
    let bytes = text.as_bytes();
    ensure!(
        bytes.len() <= MAX_SPEC_BYTES,
        "The MM0 text exceeds {MAX_SPEC_BYTES} bytes"
    );
    let mut lexemes = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        ensure!(
            byte == b'\n' || (b' '..=b'~').contains(&byte),
            "The MM0 text has an unsupported byte 0x{byte:02x} at offset {index}"
        );
        if byte == b' ' || byte == b'\n' {
            index += 1;
        } else if byte == b'-' && bytes.get(index + 1) == Some(&b'-') {
            let end = bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .context("A line comment lacks its final newline")?;
            for (offset, byte) in bytes[index..index + end].iter().enumerate() {
                ensure!(
                    (b' '..=b'~').contains(byte),
                    "The MM0 comment has an unsupported byte 0x{byte:02x} at offset {}",
                    index + offset
                );
            }
            index += end + 1;
        } else if byte == b'$' || byte == b'"' {
            let close = bytes[index + 1..]
                .iter()
                .position(|candidate| *candidate == byte)
                .with_context(|| {
                    format!("An unterminated quoted string starts at offset {index}")
                })?;
            let end = index + 1 + close;
            let inner = &text[index + 1..end];
            for (offset, byte) in inner.bytes().enumerate() {
                ensure!(
                    byte == b'\n' || (b' '..=b'~').contains(&byte),
                    "The MM0 string has an unsupported byte 0x{byte:02x} at offset {}",
                    index + 1 + offset
                );
            }
            let token = if byte == b'$' {
                Token::Math(collapse(inner))
            } else {
                ensure!(
                    !inner.contains('\n'),
                    "A quoted import name spans lines at offset {index}"
                );
                Token::Text(inner.to_owned())
            };
            lexemes.push(Lexeme {
                token,
                start: index,
                end: end + 1,
            });
            index = end + 1;
        } else if identifier_start(byte) {
            let length = bytes[index..]
                .iter()
                .position(|byte| !identifier_rest(*byte))
                .unwrap_or(bytes.len() - index);
            let word = &text[index..index + length];
            let token = if word == "_" {
                Token::Symbol(b'_')
            } else {
                Token::Ident(word.to_owned())
            };
            lexemes.push(Lexeme {
                token,
                start: index,
                end: index + length,
            });
            index += length;
        } else if byte.is_ascii_digit() {
            let length = bytes[index..]
                .iter()
                .position(|byte| !byte.is_ascii_digit())
                .unwrap_or(bytes.len() - index);
            let number = &text[index..index + length];
            ensure!(
                number == "0" || !number.starts_with('0'),
                "The MM0 number {number} has a leading zero"
            );
            ensure!(
                bytes
                    .get(index + length)
                    .is_none_or(|next| !identifier_rest(*next)),
                "An MM0 identifier cannot start with a digit at offset {index}"
            );
            lexemes.push(Lexeme {
                token: Token::Number(number.to_owned()),
                start: index,
                end: index + length,
            });
            index += length;
        } else if b"*.:;()>{}=".contains(&byte) {
            lexemes.push(Lexeme {
                token: Token::Symbol(byte),
                start: index,
                end: index + 1,
            });
            index += 1;
        } else {
            bail!(
                "The MM0 text has an unexpected character {:?} at offset {index}",
                char::from(byte)
            );
        }
    }
    Ok(lexemes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Kind {
    Sort,
    Term,
    Def,
    Axiom,
    Theorem,
    Delimiter,
    Prefix,
    Infixl,
    Infixr,
    Notation,
    Coercion,
    Input,
    Output,
    Import,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Sort => "sort",
            Self::Term => "term",
            Self::Def => "def",
            Self::Axiom => "axiom",
            Self::Theorem => "theorem",
            Self::Delimiter => "delimiter",
            Self::Prefix => "prefix",
            Self::Infixl => "infixl",
            Self::Infixr => "infixr",
            Self::Notation => "notation",
            Self::Coercion => "coercion",
            Self::Input => "input",
            Self::Output => "output",
            Self::Import => "import",
        }
    }
}

/// One binder name. A dummy name starts with `.` in definitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BinderName {
    pub name: String,
    pub dummy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BinderType {
    Sort {
        sort: String,
        dependencies: Vec<String>,
    },
    Formula(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Binder {
    pub names: Vec<BinderName>,
    /// Curly braces declare bound variables.
    pub bound: bool,
    pub kind: BinderType,
}

/// One declaration and its exact token identity.
#[derive(Debug, Clone)]
pub(super) struct Statement {
    pub kind: Kind,
    pub name: Option<String>,
    pub tokens: Vec<Token>,
    pub span: Range<usize>,
    pub binders: Vec<Binder>,
    /// The arrow items after the colon. The last item is the result or the conclusion.
    pub arrows: Vec<BinderType>,
    /// A definition body, when the declaration has one.
    pub body: Option<String>,
    /// Sort modifiers or notation details in source order.
    pub modifiers: Vec<String>,
}

impl Statement {
    /// The token identity rendered with single spaces.
    pub(super) fn canonical(&self) -> String {
        canonical(&self.tokens)
    }

    /// Hypotheses and anonymous argument types are every arrow item except the last.
    pub(super) fn conclusion(&self) -> Option<&str> {
        match self.arrows.last()? {
            BinderType::Formula(text) => Some(text),
            BinderType::Sort { .. } => None,
        }
    }

    pub(super) fn hypotheses(&self) -> usize {
        let binders = self
            .binders
            .iter()
            .filter(|binder| matches!(binder.kind, BinderType::Formula(_)))
            .map(|binder| binder.names.len())
            .sum::<usize>();
        let arrows = self.arrows[..self.arrows.len().saturating_sub(1)]
            .iter()
            .filter(|item| matches!(item, BinderType::Formula(_)))
            .count();
        binders + arrows
    }

    /// Argument count of a term or definition: binder names and leading arrow types.
    fn arity(&self) -> usize {
        let named = self
            .binders
            .iter()
            .map(|binder| binder.names.iter().filter(|name| !name.dummy).count())
            .sum::<usize>();
        named + self.arrows.len().saturating_sub(1)
    }

    /// Argument names in order, or `None` when an arrow type hides one.
    fn argument_names(&self) -> Option<Vec<String>> {
        if self.arrows.len() != 1 {
            return None;
        }
        Some(
            self.binders
                .iter()
                .flat_map(|binder| binder.names.iter())
                .filter(|name| !name.dummy)
                .map(|name| name.name.clone())
                .collect(),
        )
    }

    fn has_dummies(&self) -> bool {
        self.binders
            .iter()
            .flat_map(|binder| binder.names.iter())
            .any(|name| name.dummy)
    }
}

pub(super) fn canonical(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(Token::render)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse one declaration supplied outside a specification, such as a frozen request entry.
pub(super) fn declaration(text: &str) -> Result<Statement> {
    let mut statements = statements(text)?;
    ensure!(
        statements.len() == 1,
        "A declaration must hold exactly one MM0 statement, not {}",
        statements.len()
    );
    Ok(statements.remove(0))
}

/// Split MM0 text into statements and parse each statement header.
pub(super) fn statements(text: &str) -> Result<Vec<Statement>> {
    let lexemes = lex(text)?;
    let mut result = Vec::new();
    let mut current: Vec<Lexeme> = Vec::new();
    for lexeme in lexemes {
        let end = lexeme.token == Token::Symbol(b';');
        current.push(lexeme);
        if end {
            result.push(statement(std::mem::take(&mut current))?);
        }
    }
    ensure!(
        current.is_empty(),
        "The MM0 text ends inside a statement at offset {}",
        current[0].start
    );
    Ok(result)
}

struct Cursor<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn next(&mut self) -> Result<&Token> {
        let token = self
            .tokens
            .get(self.index)
            .context("An MM0 statement ends early")?;
        self.index += 1;
        Ok(token)
    }

    fn symbol(&mut self, symbol: u8) -> Result<()> {
        let token = self.next()?;
        ensure!(
            *token == Token::Symbol(symbol),
            "Expected {:?} in an MM0 statement, found {}",
            char::from(symbol),
            token.render()
        );
        Ok(())
    }

    fn eat(&mut self, symbol: u8) -> bool {
        if self.peek() == Some(&Token::Symbol(symbol)) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn ident(&mut self) -> Result<String> {
        match self.next()? {
            Token::Ident(name) => Ok(name.clone()),
            token => bail!("Expected an identifier, found {}", token.render()),
        }
    }

    fn math(&mut self) -> Result<String> {
        match self.next()? {
            Token::Math(text) => Ok(text.clone()),
            token => bail!("Expected a math string, found {}", token.render()),
        }
    }

    fn done(&self) -> bool {
        self.index == self.tokens.len()
    }
}

fn statement(lexemes: Vec<Lexeme>) -> Result<Statement> {
    let span = lexemes[0].start..lexemes[lexemes.len() - 1].end;
    let tokens: Vec<Token> = lexemes.into_iter().map(|lexeme| lexeme.token).collect();
    let body = &tokens[..tokens.len() - 1];
    let mut cursor = Cursor {
        tokens: body,
        index: 0,
    };
    let mut modifiers = Vec::new();
    while let Some(Token::Ident(word)) = cursor.peek()
        && matches!(word.as_str(), "pure" | "strict" | "provable" | "free")
    {
        modifiers.push(word.clone());
        cursor.index += 1;
    }
    let keyword = cursor.ident()?;
    let mut parsed = Statement {
        kind: Kind::Sort,
        name: None,
        tokens: tokens.clone(),
        span,
        binders: Vec::new(),
        arrows: Vec::new(),
        body: None,
        modifiers,
    };
    ensure!(
        parsed.modifiers.is_empty() || keyword == "sort",
        "Sort modifiers precede {keyword}"
    );
    match keyword.as_str() {
        "sort" => {
            parsed.name = Some(cursor.ident()?);
        }
        "term" | "axiom" | "theorem" | "def" => {
            parsed.kind = match keyword.as_str() {
                "term" => Kind::Term,
                "axiom" => Kind::Axiom,
                "theorem" => Kind::Theorem,
                _ => Kind::Def,
            };
            parsed.name = Some(cursor.ident()?);
            parsed.binders = binders(&mut cursor, parsed.kind)?;
            cursor.symbol(b':')?;
            parsed.arrows = arrows(&mut cursor, parsed.kind)?;
            if parsed.kind == Kind::Def && cursor.eat(b'=') {
                parsed.body = Some(cursor.math()?);
            }
        }
        "delimiter" => {
            parsed.kind = Kind::Delimiter;
            parsed.modifiers.push(cursor.math()?);
            if !cursor.done() {
                parsed.modifiers.push(cursor.math()?);
            }
        }
        "prefix" | "infixl" | "infixr" => {
            parsed.kind = match keyword.as_str() {
                "prefix" => Kind::Prefix,
                "infixl" => Kind::Infixl,
                _ => Kind::Infixr,
            };
            parsed.name = Some(cursor.ident()?);
            cursor.symbol(b':')?;
            let constant = cursor.math()?;
            ensure!(
                !constant.is_empty() && !constant.contains(' '),
                "A notation constant must be one token"
            );
            ensure!(
                cursor.ident()? == "prec",
                "Expected prec after a notation constant"
            );
            let precedence = match cursor.next()? {
                Token::Number(number) => number.clone(),
                Token::Ident(word) if word == "max" => word.clone(),
                token => bail!("Expected a precedence, found {}", token.render()),
            };
            parsed.modifiers = vec![constant, precedence];
        }
        "notation" => {
            parsed.kind = Kind::Notation;
            parsed.name = Some(cursor.ident()?);
            // Record the first constant. A math term that uses it is unsupported here.
            while let Some(token) = cursor.peek() {
                if let Token::Math(constant) = token {
                    parsed.modifiers.push(constant.clone());
                }
                cursor.index += 1;
            }
            ensure!(
                !parsed.modifiers.is_empty(),
                "A notation statement names no constant"
            );
        }
        "coercion" => {
            parsed.kind = Kind::Coercion;
            parsed.name = Some(cursor.ident()?);
            cursor.symbol(b':')?;
            let from = cursor.ident()?;
            cursor.symbol(b'>')?;
            let to = cursor.ident()?;
            parsed.modifiers = vec![from, to];
        }
        "input" | "output" => {
            parsed.kind = if keyword == "input" {
                Kind::Input
            } else {
                Kind::Output
            };
            cursor.index = body.len();
        }
        "import" => {
            parsed.kind = Kind::Import;
            match cursor.next()? {
                Token::Text(name) => parsed.name = Some(name.clone()),
                token => bail!("Expected a quoted import name, found {}", token.render()),
            }
        }
        other => bail!("Unsupported MM0 statement keyword {other}"),
    }
    ensure!(
        cursor.done(),
        "The MM0 {} statement has trailing tokens",
        parsed.kind.label()
    );
    Ok(parsed)
}

fn binders(cursor: &mut Cursor<'_>, kind: Kind) -> Result<Vec<Binder>> {
    let mut binders = Vec::new();
    loop {
        let bound = if cursor.eat(b'{') {
            true
        } else if cursor.eat(b'(') {
            false
        } else {
            return Ok(binders);
        };
        let mut names = Vec::new();
        loop {
            match cursor.peek() {
                Some(Token::Ident(name)) => {
                    names.push(BinderName {
                        name: name.clone(),
                        dummy: false,
                    });
                    cursor.index += 1;
                }
                Some(Token::Symbol(b'_')) => {
                    names.push(BinderName {
                        name: "_".into(),
                        dummy: false,
                    });
                    cursor.index += 1;
                }
                Some(Token::Symbol(b'.')) if kind == Kind::Def => {
                    cursor.index += 1;
                    names.push(BinderName {
                        name: cursor.ident()?,
                        dummy: true,
                    });
                }
                _ => break,
            }
        }
        ensure!(!names.is_empty(), "An MM0 binder group names no variable");
        cursor.symbol(b':')?;
        let binder_kind = binder_type(cursor, kind)?;
        cursor.symbol(if bound { b'}' } else { b')' })?;
        ensure!(
            !(bound && matches!(binder_kind, BinderType::Formula(_))),
            "A bound MM0 binder cannot hold a formula"
        );
        binders.push(Binder {
            names,
            bound,
            kind: binder_kind,
        });
    }
}

fn binder_type(cursor: &mut Cursor<'_>, kind: Kind) -> Result<BinderType> {
    if let Some(Token::Math(_)) = cursor.peek() {
        ensure!(
            matches!(kind, Kind::Axiom | Kind::Theorem),
            "Only an axiom or theorem binder can hold a formula"
        );
        return Ok(BinderType::Formula(cursor.math()?));
    }
    let sort = cursor.ident()?;
    let mut dependencies = Vec::new();
    while let Some(Token::Ident(name)) = cursor.peek() {
        dependencies.push(name.clone());
        cursor.index += 1;
    }
    Ok(BinderType::Sort { sort, dependencies })
}

fn arrows(cursor: &mut Cursor<'_>, kind: Kind) -> Result<Vec<BinderType>> {
    let mut items = vec![binder_type(cursor, kind)?];
    while cursor.eat(b'>') {
        items.push(binder_type(cursor, kind)?);
    }
    if kind == Kind::Def {
        ensure!(items.len() == 1, "A definition has one result sort");
    }
    if matches!(kind, Kind::Axiom | Kind::Theorem) {
        ensure!(
            matches!(items.last(), Some(BinderType::Formula(_))),
            "An assertion must end with a formula"
        );
    }
    Ok(items)
}

/// The exact `mm0-rs join -H -b` result.
pub(super) struct Joined {
    pub bytes: Vec<u8>,
    /// Imported base files in their first inclusion order.
    pub imports: Vec<String>,
}

/// Flatten the caller theory with the pinned base files.
///
/// This follows `mm0-rs/src/joiner.rs` with comments disabled: each first
/// `import` is replaced by the joined imported text, and repeated imports vanish.
/// A file enters at most once, so the recursion ends.
pub(super) fn join(theory: &str, base: &BTreeMap<String, String>) -> Result<Joined> {
    let mut joined = Joined {
        bytes: Vec::new(),
        imports: Vec::new(),
    };
    let mut working = BTreeSet::new();
    join_file(theory, base, &mut working, &mut joined)?;
    Ok(joined)
}

fn join_file(
    text: &str,
    base: &BTreeMap<String, String>,
    working: &mut BTreeSet<String>,
    joined: &mut Joined,
) -> Result<()> {
    let mut start = 0;
    for statement in statements(text)? {
        if statement.kind != Kind::Import {
            continue;
        }
        let name = statement.name.clone().context("An import names no file")?;
        let imported = base.get(&name).with_context(|| {
            format!("The import {name} is not a pinned base theory file of this profile")
        })?;
        joined
            .bytes
            .extend_from_slice(&text.as_bytes()[start..statement.span.start]);
        if working.insert(name.clone()) {
            joined.imports.push(name.clone());
            join_file(imported, base, working, joined)?;
        }
        start = statement.span.end;
    }
    joined.bytes.extend_from_slice(&text.as_bytes()[start..]);
    Ok(())
}

/// One parsed math term. Coercions do not appear here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MathTerm {
    Variable(String),
    Apply(String, Vec<MathTerm>),
}

#[derive(Debug, Clone)]
struct NotationEntry {
    term: String,
    precedence: u32,
    kind: Kind,
    declared_at: usize,
}

/// Notation, delimiter, and declaration facts of one specification.
pub(super) struct Environment<'a> {
    statements: &'a [Statement],
    left: BTreeSet<u8>,
    right: BTreeSet<u8>,
    notations: BTreeMap<String, Vec<NotationEntry>>,
    general: BTreeMap<String, usize>,
    terms: BTreeMap<String, usize>,
}

impl<'a> Environment<'a> {
    pub(super) fn new(statements: &'a [Statement]) -> Result<Self> {
        let mut environment = Self {
            statements,
            left: BTreeSet::new(),
            right: BTreeSet::new(),
            notations: BTreeMap::new(),
            general: BTreeMap::new(),
            terms: BTreeMap::new(),
        };
        for (index, statement) in statements.iter().enumerate() {
            match statement.kind {
                Kind::Delimiter => {
                    let sets: Vec<BTreeSet<u8>> = statement
                        .modifiers
                        .iter()
                        .map(|text| {
                            text.split(' ')
                                .filter(|item| !item.is_empty())
                                .map(|item| {
                                    ensure!(
                                        item.len() == 1,
                                        "An MM0 delimiter must be one character"
                                    );
                                    Ok(item.as_bytes()[0])
                                })
                                .collect::<Result<BTreeSet<u8>>>()
                        })
                        .collect::<Result<_>>()?;
                    if let [both] = sets.as_slice() {
                        environment.left.extend(both);
                        environment.right.extend(both);
                    } else {
                        environment.left.extend(&sets[0]);
                        environment.right.extend(&sets[1]);
                    }
                }
                Kind::Prefix | Kind::Infixl | Kind::Infixr => {
                    let name = statement.name.clone().context("A notation names no term")?;
                    let precedence = if statement.modifiers[1] == "max" {
                        MAX_PRECEDENCE
                    } else {
                        statement.modifiers[1]
                            .parse::<u32>()
                            .context("A notation precedence is out of range")?
                    };
                    environment
                        .notations
                        .entry(statement.modifiers[0].clone())
                        .or_default()
                        .push(NotationEntry {
                            term: name,
                            precedence,
                            kind: statement.kind,
                            declared_at: index,
                        });
                }
                Kind::Notation => {
                    for constant in &statement.modifiers {
                        environment.general.entry(constant.clone()).or_insert(index);
                    }
                }
                Kind::Term | Kind::Def => {
                    let name = statement.name.clone().context("A term names nothing")?;
                    environment.terms.entry(name).or_insert(index);
                }
                _ => {}
            }
        }
        Ok(environment)
    }

    /// The declaration of a term or definition before `upto`.
    pub(super) fn term(&self, name: &str, upto: usize) -> Option<&'a Statement> {
        let index = *self.terms.get(name)?;
        (index < upto).then(|| &self.statements[index])
    }

    fn notation(&self, token: &str, upto: usize) -> Option<&NotationEntry> {
        self.notations
            .get(token)?
            .iter()
            .find(|entry| entry.declared_at < upto)
    }

    fn tokens(&self, text: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        for chunk in text.split(' ').filter(|chunk| !chunk.is_empty()) {
            let mut current = String::new();
            for byte in chunk.bytes() {
                if self.right.contains(&byte) && !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
                current.push(char::from(byte));
                if self.left.contains(&byte) {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            if !current.is_empty() {
                tokens.push(current);
            }
        }
        tokens
    }

    /// Parse a math string with notations and terms declared before `upto`.
    pub(super) fn parse(
        &self,
        text: &str,
        variables: &BTreeSet<String>,
        upto: usize,
    ) -> Result<MathTerm> {
        let tokens = self.tokens(text);
        let mut parser = MathParser {
            environment: self,
            tokens: &tokens,
            index: 0,
            variables,
            upto,
            depth: 0,
        };
        let term = parser.expression(0)?;
        ensure!(
            parser.index == tokens.len(),
            "Unexpected math token {}",
            tokens[parser.index]
        );
        Ok(term)
    }
}

struct MathParser<'a, 'b> {
    environment: &'b Environment<'a>,
    tokens: &'b [String],
    index: usize,
    variables: &'b BTreeSet<String>,
    upto: usize,
    depth: usize,
}

impl MathParser<'_, '_> {
    fn next(&mut self) -> Result<String> {
        let token = self
            .tokens
            .get(self.index)
            .cloned()
            .context("A math string ends early")?;
        self.index += 1;
        Ok(token)
    }

    fn expression(&mut self, precedence: u32) -> Result<MathTerm> {
        self.depth += 1;
        ensure!(self.depth <= MAX_DEPTH, "A math term nests too deeply");
        let left = self.prefix(precedence)?;
        let result = self.infix(precedence, left);
        self.depth -= 1;
        result
    }

    fn prefix(&mut self, precedence: u32) -> Result<MathTerm> {
        let token = self.next()?;
        if token == "(" {
            let inner = self.expression(0)?;
            ensure!(self.next()? == ")", "Expected ) in a math string");
            return Ok(inner);
        }
        if let Some(entry) = self.environment.notation(&token, self.upto).cloned() {
            ensure!(
                entry.kind == Kind::Prefix,
                "The infix token {token} cannot start a math term"
            );
            ensure!(
                entry.precedence >= precedence,
                "The prefix token {token} has a lower precedence than its position"
            );
            let declaration = self
                .environment
                .term(&entry.term, self.upto)
                .with_context(|| format!("The notation term {} is undeclared", entry.term))?;
            let arity = declaration.arity();
            let mut arguments = Vec::with_capacity(arity);
            for index in 0..arity {
                let level = if index + 1 == arity {
                    entry.precedence
                } else {
                    MAX_PRECEDENCE
                };
                arguments.push(self.expression(level)?);
            }
            return Ok(MathTerm::Apply(entry.term.clone(), arguments));
        }
        ensure!(
            !self
                .environment
                .general
                .get(&token)
                .is_some_and(|index| *index < self.upto),
            "The general notation token {token} is unsupported in this profile"
        );
        if self.variables.contains(&token) {
            return Ok(MathTerm::Variable(token));
        }
        let declaration = self
            .environment
            .term(&token, self.upto)
            .with_context(|| format!("Unknown math token {token}"))?;
        let arity = declaration.arity();
        if arity > 0 {
            ensure!(
                precedence <= APPLICATION,
                "The application of {token} needs parentheses at this precedence"
            );
        }
        let mut arguments = Vec::with_capacity(arity);
        for _ in 0..arity {
            arguments.push(self.expression(MAX_PRECEDENCE)?);
        }
        Ok(MathTerm::Apply(token, arguments))
    }

    fn infix(&mut self, precedence: u32, mut left: MathTerm) -> Result<MathTerm> {
        while let Some(token) = self.tokens.get(self.index) {
            let Some(entry) = self.environment.notation(token, self.upto) else {
                break;
            };
            if !matches!(entry.kind, Kind::Infixl | Kind::Infixr) || entry.precedence < precedence {
                break;
            }
            let entry = entry.clone();
            self.index += 1;
            let right_level = if entry.kind == Kind::Infixr {
                entry.precedence
            } else {
                entry.precedence.saturating_add(1)
            };
            let mut right = self.prefix(right_level)?;
            while let Some(next) = self.tokens.get(self.index) {
                let Some(following) = self.environment.notation(next, self.upto) else {
                    break;
                };
                if !matches!(following.kind, Kind::Infixl | Kind::Infixr)
                    || following.precedence < right_level
                {
                    break;
                }
                let level = following.precedence;
                self.depth += 1;
                ensure!(self.depth <= MAX_DEPTH, "A math term nests too deeply");
                right = self.infix(level, right)?;
                self.depth -= 1;
            }
            left = MathTerm::Apply(entry.term, vec![left, right]);
        }
        Ok(left)
    }
}

/// Evaluate a closed natural-number term in the standard model.
///
/// The primitives are `d0`, `suc`, `add`, `mul`, the hexadecimal digit terms, and the
/// `h2n` coercion. A definition unfolds when it has a body and no dummy variables.
/// Every other term, including an abstract definition, is not a numeral.
/// The interpretation stage requires the pinned declarations of these primitives.
pub(super) fn numeral(environment: &Environment<'_>, term: &MathTerm, upto: usize) -> Option<u128> {
    numeral_at(environment, term, upto, 0)
}

fn numeral_at(
    environment: &Environment<'_>,
    term: &MathTerm,
    upto: usize,
    depth: usize,
) -> Option<u128> {
    if depth > MAX_DEPTH {
        return None;
    }
    let MathTerm::Apply(name, arguments) = term else {
        return None;
    };
    let value = |index: usize| numeral_at(environment, &arguments[index], upto, depth + 1);
    match (name.as_str(), arguments.len()) {
        ("d0", 0) => return Some(0),
        ("suc", 1) => return value(0)?.checked_add(1),
        ("add", 2) => return value(0)?.checked_add(value(1)?),
        ("mul", 2) => return value(0)?.checked_mul(value(1)?),
        ("h2n", 1) => return value(0),
        _ => {}
    }
    if let Some(digit) = hex_digit(name)
        && arguments.is_empty()
    {
        return Some(digit);
    }
    let declaration = environment.term(name, upto)?;
    if declaration.kind != Kind::Def || declaration.has_dummies() {
        return None;
    }
    let body = declaration.body.as_ref()?;
    let parameters = declaration.argument_names()?;
    if parameters.len() != arguments.len() {
        return None;
    }
    let names: BTreeSet<String> = parameters.iter().cloned().collect();
    let position = environment.terms.get(name.as_str()).copied()?;
    let parsed = environment.parse(body, &names, position).ok()?;
    let substituted = substitute(&parsed, &parameters, arguments);
    numeral_at(environment, &substituted, upto, depth + 1)
}

/// Hexadecimal digit terms `x0` through `xf` and the value that `h2n` axioms give them.
pub(super) fn hex_digit(name: &str) -> Option<u128> {
    let digit = name.strip_prefix('x')?;
    if digit.len() != 1 {
        return None;
    }
    u128::from_str_radix(digit, 16).ok().filter(|_| {
        digit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
    })
}

fn substitute(term: &MathTerm, parameters: &[String], arguments: &[MathTerm]) -> MathTerm {
    match term {
        MathTerm::Variable(name) => parameters
            .iter()
            .position(|parameter| parameter == name)
            .map_or_else(|| term.clone(), |index| arguments[index].clone()),
        MathTerm::Apply(name, inner) => MathTerm::Apply(
            name.clone(),
            inner
                .iter()
                .map(|item| substitute(item, parameters, arguments))
                .collect(),
        ),
    }
}

/// An axiom with no hypothesis whose conclusion is one variable proves every proposition.
pub(super) fn arbitrary_proposition(statement: &Statement) -> bool {
    if statement.kind != Kind::Axiom || statement.hypotheses() != 0 {
        return false;
    }
    let Some(conclusion) = statement.conclusion() else {
        return false;
    };
    statement
        .binders
        .iter()
        .flat_map(|binder| binder.names.iter())
        .any(|name| name.name == conclusion)
}
