use crate::path::{Path, Segment};
use crate::scope::{Scope, path_dependencies, resolve_value};
use crate::store::Store;
use crate::value::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    source: String,
    root: Expr,
    paths: Vec<Path>,
}

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Literal(Value),
    Path(Path),
    Negate(Box<Expr>),
    Positive(Box<Expr>),
    Not(Box<Expr>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        when_true: Box<Expr>,
        when_false: Box<Expr>,
    },
    Call {
        name: &'static str,
        args: Vec<Expr>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

impl Expression {
    pub fn parse(source: &str) -> Self {
        let source = source.trim();
        assert!(!source.is_empty(), "an expression is not empty");
        let mut parser = Parser {
            source,
            tokens: tokenize(source),
            cursor: 0,
        };
        let root = parser.parse_conditional();
        let trailing = parser.peek();
        assert!(
            matches!(trailing.token, Token::End),
            "expression {source:?} has unexpected input at {}",
            trailing.position
        );
        let mut paths = Vec::new();
        collect_paths(&root, &mut paths);
        Self {
            source: source.to_string(),
            root,
            paths,
        }
    }

    pub fn literal(value: Value) -> Self {
        let source = match &value {
            Value::Null => "null".to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Int(number) => number.to_string(),
            Value::Float(number) => number.to_string(),
            Value::Text(text) => format!("{text:?}"),
            other => format!("{other:?}"),
        };
        Self {
            source,
            root: Expr::Literal(value),
            paths: Vec::new(),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn evaluate(&self, store: &Store, scope: Option<&Scope>) -> Value {
        self.root.evaluate(store, scope, &self.source)
    }

    pub fn dependencies(&self) -> Vec<Path> {
        self.paths.clone()
    }

    pub fn dependencies_scoped(&self, scope: Option<&Scope>) -> Vec<Path> {
        if scope.is_none() {
            return self.paths.clone();
        }
        let mut paths = Vec::new();
        for path in &self.paths {
            for dependency in path_dependencies(path, scope) {
                if !paths.contains(&dependency) {
                    paths.push(dependency);
                }
            }
        }
        paths
    }
}

fn collect_paths(expression: &Expr, paths: &mut Vec<Path>) {
    match expression {
        Expr::Literal(_) => {}
        Expr::Path(path) => {
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        Expr::Negate(inner) | Expr::Positive(inner) | Expr::Not(inner) => {
            collect_paths(inner, paths);
        }
        Expr::Binary { left, right, .. } => {
            collect_paths(left, paths);
            collect_paths(right, paths);
        }
        Expr::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            collect_paths(condition, paths);
            collect_paths(when_true, paths);
            collect_paths(when_false, paths);
        }
        Expr::Call { args, .. } => {
            for argument in args {
                collect_paths(argument, paths);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Int(i64),
    Float(f64),
    Text(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqualEqual,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    AndAnd,
    OrOr,
    Bang,
    Question,
    Colon,
    LeftParen,
    RightParen,
    Comma,
    Dot,
    End,
}

#[derive(Clone, Debug, PartialEq)]
struct PositionedToken {
    position: usize,
    token: Token,
}

fn peek_char(source: &str, offset: usize) -> Option<char> {
    source[offset..].chars().next()
}

fn identifier_start(character: char) -> bool {
    character.is_alphabetic() || character == '_'
}

fn identifier_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn tokenize(source: &str) -> Vec<PositionedToken> {
    let mut tokens = Vec::new();
    let mut offset = 0usize;
    loop {
        let Some(character) = peek_char(source, offset) else {
            tokens.push(PositionedToken {
                position: source.len(),
                token: Token::End,
            });
            return tokens;
        };
        if character.is_whitespace() {
            offset += character.len_utf8();
            continue;
        }
        let position = offset;
        let token = match character {
            '\'' | '"' => {
                let quote = character;
                offset += character.len_utf8();
                let mut text = String::new();
                loop {
                    let Some(inner) = peek_char(source, offset) else {
                        panic!("expression {source:?} has an unclosed string at {position}");
                    };
                    offset += inner.len_utf8();
                    if inner == quote {
                        break;
                    }
                    if inner == '\\' {
                        let Some(escaped) = peek_char(source, offset) else {
                            panic!("expression {source:?} has an unclosed escape at {position}");
                        };
                        offset += escaped.len_utf8();
                        match escaped {
                            '\\' => text.push('\\'),
                            '\'' => text.push('\''),
                            '"' => text.push('"'),
                            'n' => text.push('\n'),
                            'r' => text.push('\r'),
                            't' => text.push('\t'),
                            other => panic!(
                                "expression {source:?} has an unknown escape \\{other} at {position}"
                            ),
                        }
                    } else {
                        text.push(inner);
                    }
                }
                Token::Text(text)
            }
            character if character.is_ascii_digit() => {
                let mut digits = String::new();
                while let Some(digit) = peek_char(source, offset)
                    && digit.is_ascii_digit()
                {
                    digits.push(digit);
                    offset += digit.len_utf8();
                }
                let mut float = false;
                let after_dot =
                    matches!(tokens.last(), Some(token) if matches!(&token.token, Token::Dot));
                if !after_dot
                    && peek_char(source, offset) == Some('.')
                    && peek_char(source, offset + 1).is_some_and(|digit| digit.is_ascii_digit())
                {
                    float = true;
                    digits.push('.');
                    offset += 1;
                    while let Some(digit) = peek_char(source, offset)
                        && digit.is_ascii_digit()
                    {
                        digits.push(digit);
                        offset += digit.len_utf8();
                    }
                }
                if let Some(exponent) = peek_char(source, offset)
                    && (exponent == 'e' || exponent == 'E')
                {
                    float = true;
                    digits.push(exponent);
                    offset += 1;
                    if let Some(sign) = peek_char(source, offset)
                        && (sign == '+' || sign == '-')
                    {
                        digits.push(sign);
                        offset += 1;
                    }
                    let start = digits.len();
                    while let Some(digit) = peek_char(source, offset)
                        && digit.is_ascii_digit()
                    {
                        digits.push(digit);
                        offset += digit.len_utf8();
                    }
                    assert!(
                        digits.len() > start,
                        "expression {source:?} has an incomplete exponent at {position}"
                    );
                }
                if float {
                    Token::Float(digits.parse::<f64>().unwrap_or_else(|_| {
                        panic!("expression {source:?} has an invalid number {digits:?}")
                    }))
                } else {
                    Token::Int(digits.parse::<i64>().unwrap_or_else(|_| {
                        panic!("expression {source:?} has an invalid integer {digits:?}")
                    }))
                }
            }
            character if identifier_start(character) => {
                let mut name = String::new();
                while let Some(part) = peek_char(source, offset)
                    && identifier_character(part)
                {
                    name.push(part);
                    offset += part.len_utf8();
                }
                Token::Ident(name)
            }
            '+' => {
                offset += 1;
                Token::Plus
            }
            '-' => {
                offset += 1;
                Token::Minus
            }
            '*' => {
                offset += 1;
                Token::Star
            }
            '/' => {
                offset += 1;
                Token::Slash
            }
            '%' => {
                offset += 1;
                Token::Percent
            }
            '=' => {
                offset += 1;
                assert!(
                    peek_char(source, offset) == Some('='),
                    "expression {source:?} uses '=' instead of '==' at {position}"
                );
                offset += 1;
                Token::EqualEqual
            }
            '!' => {
                offset += 1;
                if peek_char(source, offset) == Some('=') {
                    offset += 1;
                    Token::NotEqual
                } else {
                    Token::Bang
                }
            }
            '<' => {
                offset += 1;
                if peek_char(source, offset) == Some('=') {
                    offset += 1;
                    Token::LessEqual
                } else {
                    Token::Less
                }
            }
            '>' => {
                offset += 1;
                if peek_char(source, offset) == Some('=') {
                    offset += 1;
                    Token::GreaterEqual
                } else {
                    Token::Greater
                }
            }
            '&' => {
                offset += 1;
                assert!(
                    peek_char(source, offset) == Some('&'),
                    "expression {source:?} uses '&' instead of '&&' at {position}"
                );
                offset += 1;
                Token::AndAnd
            }
            '|' => {
                offset += 1;
                assert!(
                    peek_char(source, offset) == Some('|'),
                    "expression {source:?} uses '|' instead of '||' at {position}"
                );
                offset += 1;
                Token::OrOr
            }
            '?' => {
                offset += 1;
                Token::Question
            }
            ':' => {
                offset += 1;
                Token::Colon
            }
            '(' => {
                offset += 1;
                Token::LeftParen
            }
            ')' => {
                offset += 1;
                Token::RightParen
            }
            ',' => {
                offset += 1;
                Token::Comma
            }
            '.' => {
                offset += 1;
                Token::Dot
            }
            other => {
                panic!("expression {source:?} has an unexpected character {other:?} at {position}")
            }
        };
        tokens.push(PositionedToken { position, token });
    }
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<PositionedToken>,
    cursor: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &PositionedToken {
        &self.tokens[self.cursor]
    }

    fn bump(&mut self) -> PositionedToken {
        let token = self.tokens[self.cursor].clone();
        if !matches!(token.token, Token::End) {
            self.cursor += 1;
        }
        token
    }

    fn expect(&mut self, expected: Token) {
        let at = self.bump();
        assert!(
            at.token == expected,
            "expression {:?} expected {expected:?} at {}",
            self.source,
            at.position
        );
    }

    fn parse_conditional(&mut self) -> Expr {
        let condition = self.parse_or();
        if matches!(self.peek().token, Token::Question) {
            self.bump();
            let when_true = self.parse_conditional();
            self.expect(Token::Colon);
            let when_false = self.parse_conditional();
            Expr::Conditional {
                condition: Box::new(condition),
                when_true: Box::new(when_true),
                when_false: Box::new(when_false),
            }
        } else {
            condition
        }
    }

    fn parse_or(&mut self) -> Expr {
        let mut left = self.parse_and();
        while matches!(self.peek().token, Token::OrOr) {
            self.bump();
            let right = self.parse_and();
            left = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn parse_and(&mut self) -> Expr {
        let mut left = self.parse_comparison();
        while matches!(self.peek().token, Token::AndAnd) {
            self.bump();
            let right = self.parse_comparison();
            left = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn parse_comparison(&mut self) -> Expr {
        let mut left = self.parse_additive();
        loop {
            let op = match self.peek().token {
                Token::EqualEqual => BinaryOp::Equal,
                Token::NotEqual => BinaryOp::NotEqual,
                Token::Less => BinaryOp::Less,
                Token::LessEqual => BinaryOp::LessEqual,
                Token::Greater => BinaryOp::Greater,
                Token::GreaterEqual => BinaryOp::GreaterEqual,
                _ => break,
            };
            self.bump();
            let right = self.parse_additive();
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn parse_additive(&mut self) -> Expr {
        let mut left = self.parse_multiplicative();
        loop {
            let op = match self.peek().token {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Subtract,
                _ => break,
            };
            self.bump();
            let right = self.parse_multiplicative();
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn parse_multiplicative(&mut self) -> Expr {
        let mut left = self.parse_unary();
        loop {
            let op = match self.peek().token {
                Token::Star => BinaryOp::Multiply,
                Token::Slash => BinaryOp::Divide,
                Token::Percent => BinaryOp::Remainder,
                _ => break,
            };
            self.bump();
            let right = self.parse_unary();
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn parse_unary(&mut self) -> Expr {
        match self.peek().token {
            Token::Minus => {
                self.bump();
                Expr::Negate(Box::new(self.parse_unary()))
            }
            Token::Plus => {
                self.bump();
                Expr::Positive(Box::new(self.parse_unary()))
            }
            Token::Bang => {
                self.bump();
                Expr::Not(Box::new(self.parse_unary()))
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Expr {
        let at = self.bump();
        match at.token {
            Token::Int(number) => Expr::Literal(Value::Int(number)),
            Token::Float(number) => Expr::Literal(Value::Float(number)),
            Token::Text(text) => Expr::Literal(Value::Text(text)),
            Token::LeftParen => {
                let inner = self.parse_conditional();
                self.expect(Token::RightParen);
                inner
            }
            Token::Ident(name) => {
                if matches!(self.peek().token, Token::LeftParen) {
                    return self.parse_call(&name, at.position);
                }
                if !matches!(self.peek().token, Token::Dot) {
                    match name.as_str() {
                        "true" => return Expr::Literal(Value::Bool(true)),
                        "false" => return Expr::Literal(Value::Bool(false)),
                        "null" => return Expr::Literal(Value::Null),
                        _ => {}
                    }
                }
                self.parse_path(name)
            }
            other => panic!(
                "expression {:?} expected a value at {}, found {other:?}",
                self.source, at.position
            ),
        }
    }

    fn parse_path(&mut self, head: String) -> Expr {
        let mut segments = vec![Segment::Key(head)];
        while matches!(self.peek().token, Token::Dot) {
            self.bump();
            let at = self.bump();
            match at.token {
                Token::Ident(part) => segments.push(Segment::Key(part)),
                Token::Int(index) if index >= 0 => {
                    let index = usize::try_from(index)
                        .unwrap_or_else(|_| panic!("index {index} does not fit in usize"));
                    segments.push(Segment::Index(index));
                }
                other => panic!(
                    "expression {:?} expected a path segment after '.' at {}, found {other:?}",
                    self.source, at.position
                ),
            }
        }
        Expr::Path(Path::from_segments(segments))
    }

    fn parse_call(&mut self, name: &str, position: usize) -> Expr {
        self.expect(Token::LeftParen);
        let mut args = Vec::new();
        if !matches!(self.peek().token, Token::RightParen) {
            loop {
                args.push(self.parse_conditional());
                if matches!(self.peek().token, Token::Comma) {
                    self.bump();
                    continue;
                }
                break;
            }
        }
        self.expect(Token::RightParen);
        let function = match name {
            "min" => "min",
            "max" => "max",
            "abs" => "abs",
            "round" => "round",
            "floor" => "floor",
            "ceil" => "ceil",
            "clamp" => "clamp",
            "len" => "len",
            "lower" => "lower",
            "upper" => "upper",
            "trim" => "trim",
            "contains" => "contains",
            "starts_with" => "starts_with",
            "ends_with" => "ends_with",
            "join" => "join",
            "text" => "text",
            other => panic!(
                "expression {:?} calls the unknown function {other:?} at {position}",
                self.source
            ),
        };
        let arity = function_arity(function);
        assert!(
            args.len() == arity,
            "expression {:?} calls {function} with {} argument(s), expected {arity}",
            self.source,
            args.len()
        );
        Expr::Call {
            name: function,
            args,
        }
    }
}

fn function_arity(name: &str) -> usize {
    match name {
        "min" | "max" | "contains" | "starts_with" | "ends_with" | "join" => 2,
        "clamp" => 3,
        _ => 1,
    }
}

impl Expr {
    fn evaluate(&self, store: &Store, scope: Option<&Scope>, source: &str) -> Value {
        match self {
            Expr::Literal(value) => value.clone(),
            Expr::Path(path) => resolve_value(store, path, scope).into_owned(),
            Expr::Negate(inner) => match inner.evaluate(store, scope, source) {
                Value::Int(number) => Value::Int(number.checked_neg().unwrap_or_else(|| {
                    panic!("expression {source:?} overflows negating {number}")
                })),
                Value::Float(number) => Value::Float(-number),
                other => panic!("expression {source:?} cannot negate {other:?}"),
            },
            Expr::Positive(inner) => match inner.evaluate(store, scope, source) {
                value @ (Value::Int(_) | Value::Float(_)) => value,
                other => panic!("expression {source:?} expects a number, found {other:?}"),
            },
            Expr::Not(inner) => Value::Bool(!expect_bool(
                inner.evaluate(store, scope, source),
                source,
                "!",
            )),
            Expr::Binary { op, left, right } => match op {
                BinaryOp::And => {
                    let left_value = expect_bool(left.evaluate(store, scope, source), source, "&&");
                    if !left_value {
                        Value::Bool(false)
                    } else {
                        Value::Bool(expect_bool(
                            right.evaluate(store, scope, source),
                            source,
                            "&&",
                        ))
                    }
                }
                BinaryOp::Or => {
                    let left_value = expect_bool(left.evaluate(store, scope, source), source, "||");
                    if left_value {
                        Value::Bool(true)
                    } else {
                        Value::Bool(expect_bool(
                            right.evaluate(store, scope, source),
                            source,
                            "||",
                        ))
                    }
                }
                _ => {
                    let left_value = left.evaluate(store, scope, source);
                    let right_value = right.evaluate(store, scope, source);
                    apply_binary(*op, left_value, right_value, source)
                }
            },
            Expr::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = expect_bool(condition.evaluate(store, scope, source), source, "?:");
                if condition {
                    when_true.evaluate(store, scope, source)
                } else {
                    when_false.evaluate(store, scope, source)
                }
            }
            Expr::Call { name, args } => evaluate_call(name, args, store, scope, source),
        }
    }
}

fn expect_bool(value: Value, source: &str, operation: &str) -> bool {
    match value {
        Value::Bool(flag) => flag,
        other => panic!("expression {source:?} expects a bool for {operation}, found {other:?}"),
    }
}

fn expect_text(value: Value, source: &str, function: &str) -> String {
    match value {
        Value::Text(text) => text,
        other => panic!("expression {source:?} expects text for {function}, found {other:?}"),
    }
}

fn numeric_value(value: &Value) -> Option<f64> {
    match value {
        Value::Int(number) => Some(*number as f64),
        Value::Float(number) => Some(*number),
        _ => None,
    }
}

fn numeric_pair(left: &Value, right: &Value, source: &str) -> (f64, f64) {
    match (numeric_value(left), numeric_value(right)) {
        (Some(left), Some(right)) => (left, right),
        _ => panic!("expression {source:?} expects numbers, found {left:?} and {right:?}"),
    }
}

fn apply_binary(op: BinaryOp, left: Value, right: Value, source: &str) -> Value {
    match op {
        BinaryOp::Equal => Value::Bool(values_equal(&left, &right)),
        BinaryOp::NotEqual => Value::Bool(!values_equal(&left, &right)),
        BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
            let ordering = match (&left, &right) {
                (Value::Text(left), Value::Text(right)) => left.cmp(right),
                _ => {
                    let (left, right) = numeric_pair(&left, &right, source);
                    left.partial_cmp(&right)
                        .unwrap_or_else(|| panic!("expression {source:?} compares NaN"))
                }
            };
            let result = match op {
                BinaryOp::Less => ordering.is_lt(),
                BinaryOp::LessEqual => ordering.is_le(),
                BinaryOp::Greater => ordering.is_gt(),
                BinaryOp::GreaterEqual => ordering.is_ge(),
                _ => unreachable!(),
            };
            Value::Bool(result)
        }
        BinaryOp::Add => match (left, right) {
            (Value::Text(mut left), Value::Text(right)) => {
                left.push_str(&right);
                Value::Text(left)
            }
            (Value::Int(left), Value::Int(right)) => Value::Int(
                left.checked_add(right)
                    .unwrap_or_else(|| panic!("expression {source:?} overflows {left} + {right}")),
            ),
            (left, right) => {
                let (left, right) = numeric_pair(&left, &right, source);
                Value::Float(left + right)
            }
        },
        BinaryOp::Subtract => match (left, right) {
            (Value::Int(left), Value::Int(right)) => Value::Int(
                left.checked_sub(right)
                    .unwrap_or_else(|| panic!("expression {source:?} overflows {left} - {right}")),
            ),
            (left, right) => {
                let (left, right) = numeric_pair(&left, &right, source);
                Value::Float(left - right)
            }
        },
        BinaryOp::Multiply => match (left, right) {
            (Value::Int(left), Value::Int(right)) => Value::Int(
                left.checked_mul(right)
                    .unwrap_or_else(|| panic!("expression {source:?} overflows {left} * {right}")),
            ),
            (left, right) => {
                let (left, right) = numeric_pair(&left, &right, source);
                Value::Float(left * right)
            }
        },
        BinaryOp::Divide => {
            let (left, right) = numeric_pair(&left, &right, source);
            assert!(right != 0.0, "expression {source:?} divides by zero");
            Value::Float(left / right)
        }
        BinaryOp::Remainder => {
            match (left, right) {
                (Value::Int(left), Value::Int(right)) => {
                    assert!(right != 0, "expression {source:?} divides by zero");
                    Value::Int(left.checked_rem(right).unwrap_or_else(|| {
                        panic!("expression {source:?} overflows {left} % {right}")
                    }))
                }
                (left, right) => {
                    let (left, right) = numeric_pair(&left, &right, source);
                    assert!(right != 0.0, "expression {source:?} divides by zero");
                    Value::Float(left % right)
                }
            }
        }
        BinaryOp::And | BinaryOp::Or => unreachable!(),
    }
}

fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Int(left), Value::Float(right)) => *left as f64 == *right,
        (Value::Float(left), Value::Int(right)) => *left == *right as f64,
        _ => left == right,
    }
}

fn evaluate_call(
    name: &str,
    args: &[Expr],
    store: &Store,
    scope: Option<&Scope>,
    source: &str,
) -> Value {
    let evaluate = |index: usize| args[index].evaluate(store, scope, source);
    match name {
        "min" | "max" => {
            let left = evaluate(0);
            let right = evaluate(1);
            let (left_num, right_num) = numeric_pair(&left, &right, source);
            let pick_left = if name == "min" {
                left_num <= right_num
            } else {
                left_num >= right_num
            };
            if pick_left { left } else { right }
        }
        "abs" => match evaluate(0) {
            Value::Int(number) => Value::Int(
                number
                    .checked_abs()
                    .unwrap_or_else(|| panic!("expression {source:?} overflows abs({number})")),
            ),
            Value::Float(number) => Value::Float(number.abs()),
            other => panic!("expression {source:?} expects a number for abs, found {other:?}"),
        },
        "round" | "floor" | "ceil" => match evaluate(0) {
            Value::Int(number) => Value::Int(number),
            Value::Float(number) => {
                assert!(
                    number.is_finite(),
                    "expression {source:?} rounds the non-finite value {number}"
                );
                let rounded = match name {
                    "round" => number.round(),
                    "floor" => number.floor(),
                    _ => number.ceil(),
                };
                assert!(
                    rounded >= i64::MIN as f64 && rounded <= i64::MAX as f64,
                    "expression {source:?} rounds {number} outside the integer range"
                );
                Value::Int(rounded as i64)
            }
            other => panic!("expression {source:?} expects a number for {name}, found {other:?}"),
        },
        "clamp" => {
            let value = evaluate(0);
            let lower = evaluate(1);
            let upper = evaluate(2);
            match (&value, &lower, &upper) {
                (Value::Int(value), Value::Int(lower), Value::Int(upper)) => {
                    assert!(
                        lower <= upper,
                        "expression {source:?} clamps with a lower bound above the upper bound"
                    );
                    Value::Int((*value).clamp(*lower, *upper))
                }
                _ => {
                    let (value_num, lower_num) = numeric_pair(&value, &lower, source);
                    let (_, upper_num) = numeric_pair(&value, &upper, source);
                    assert!(
                        lower_num <= upper_num,
                        "expression {source:?} clamps with a lower bound above the upper bound"
                    );
                    Value::Float(value_num.clamp(lower_num, upper_num))
                }
            }
        }
        "len" => match evaluate(0) {
            Value::Text(text) => Value::Int(text.chars().count() as i64),
            Value::List(items) => Value::Int(items.len() as i64),
            Value::Table(table) => Value::Int(table.len() as i64),
            other => panic!(
                "expression {source:?} expects a text, list or table for len, found {other:?}"
            ),
        },
        "lower" => Value::Text(expect_text(evaluate(0), source, "lower").to_lowercase()),
        "upper" => Value::Text(expect_text(evaluate(0), source, "upper").to_uppercase()),
        "trim" => Value::Text(expect_text(evaluate(0), source, "trim").trim().to_string()),
        "contains" => match evaluate(0) {
            Value::Text(text) => {
                let needle = expect_text(evaluate(1), source, "contains");
                Value::Bool(text.contains(&needle))
            }
            Value::List(items) => {
                let needle = evaluate(1);
                Value::Bool(items.iter().any(|item| values_equal(item, &needle)))
            }
            other => {
                panic!("expression {source:?} expects text or a list for contains, found {other:?}")
            }
        },
        "starts_with" => {
            let text = expect_text(evaluate(0), source, "starts_with");
            let prefix = expect_text(evaluate(1), source, "starts_with");
            Value::Bool(text.starts_with(&prefix))
        }
        "ends_with" => {
            let text = expect_text(evaluate(0), source, "ends_with");
            let suffix = expect_text(evaluate(1), source, "ends_with");
            Value::Bool(text.ends_with(&suffix))
        }
        "join" => {
            let items = match evaluate(0) {
                Value::List(items) => items,
                other => panic!("expression {source:?} expects a list for join, found {other:?}"),
            };
            let separator = expect_text(evaluate(1), source, "join");
            let joined = items
                .iter()
                .map(Value::display_text)
                .collect::<Vec<_>>()
                .join(&separator);
            Value::Text(joined)
        }
        "text" => Value::Text(evaluate(0).display_text()),
        other => panic!("expression {source:?} calls the unknown function {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::new(Value::parse_toml(
            r#"
            price = 12.5
            quantity = 4
            name = "ada"
            items = [{ price = 3 }, { price = 7 }]
            tags = ["a", "b"]
            ready = true
            "#,
        ))
    }

    #[test]
    fn evaluates_arithmetic_precedence_and_strings() {
        let store = store();
        assert_eq!(
            Expression::parse("price * quantity + 1").evaluate(&store, None),
            Value::Float(51.0)
        );
        assert_eq!(
            Expression::parse("(1 + 2) * 3").evaluate(&store, None),
            Value::Int(9)
        );
        assert_eq!(
            Expression::parse("-quantity + 10").evaluate(&store, None),
            Value::Int(6)
        );
        assert_eq!(
            Expression::parse("7 / 2").evaluate(&store, None),
            Value::Float(3.5)
        );
        assert_eq!(
            Expression::parse("7 % 4").evaluate(&store, None),
            Value::Int(3)
        );
        assert_eq!(
            Expression::parse("'hello ' + upper(name)").evaluate(&store, None),
            Value::Text("hello ADA".to_string())
        );
        assert_eq!(
            Expression::parse("lower(trim('  Ada  '))").evaluate(&store, None),
            Value::Text("ada".to_string())
        );
    }

    #[test]
    fn evaluates_comparisons_logic_and_conditionals_lazily() {
        let store = store();
        assert_eq!(
            Expression::parse("quantity > 2 && ready").evaluate(&store, None),
            Value::Bool(true)
        );
        assert_eq!(
            Expression::parse("!ready || price == 12.5").evaluate(&store, None),
            Value::Bool(true)
        );
        assert_eq!(
            Expression::parse("quantity == 4.0").evaluate(&store, None),
            Value::Bool(true)
        );
        assert_eq!(
            Expression::parse("name < 'bob'").evaluate(&store, None),
            Value::Bool(true)
        );
        assert_eq!(
            Expression::parse("false && 1 / 0 > 1").evaluate(&store, None),
            Value::Bool(false)
        );
        assert_eq!(
            Expression::parse("ready ? 'yes' : 1 / 0").evaluate(&store, None),
            Value::Text("yes".to_string())
        );
    }

    #[test]
    fn evaluates_functions_and_scope_paths() {
        let store = store();
        assert_eq!(
            Expression::parse("min(3, 5) + max(1, 2)").evaluate(&store, None),
            Value::Int(5)
        );
        assert_eq!(
            Expression::parse("abs(-7) + round(2.6) + floor(2.9) + ceil(2.1)")
                .evaluate(&store, None),
            Value::Int(15)
        );
        assert_eq!(
            Expression::parse("clamp(12, 0, 10)").evaluate(&store, None),
            Value::Int(10)
        );
        assert_eq!(
            Expression::parse("len(items) + len(name)").evaluate(&store, None),
            Value::Int(5)
        );
        assert_eq!(
            Expression::parse(
                "contains(name, 'd') && starts_with(name, 'a') && ends_with(name, 'a')"
            )
            .evaluate(&store, None),
            Value::Bool(true)
        );
        assert_eq!(
            Expression::parse("join(tags, '-')").evaluate(&store, None),
            Value::Text("a-b".to_string())
        );
        let scope = Scope::list(Path::parse("items"), 1);
        let expression = Expression::parse("item.price * 2");
        assert_eq!(expression.evaluate(&store, Some(&scope)), Value::Int(14));
        assert_eq!(
            expression.dependencies_scoped(Some(&scope)),
            vec![Path::parse("items.1.price")]
        );
    }

    #[test]
    fn text_function_formats_values() {
        let store = store();
        assert_eq!(
            Expression::parse("text(quantity) + ' items'").evaluate(&store, None),
            Value::Text("4 items".to_string())
        );
    }

    #[test]
    #[should_panic(expected = "divides by zero")]
    fn division_by_zero_is_rejected() {
        let store = store();
        Expression::parse("1 / 0").evaluate(&store, None);
    }

    #[test]
    #[should_panic(expected = "unknown function")]
    fn unknown_functions_are_rejected() {
        Expression::parse("nothing(1)");
    }
}
