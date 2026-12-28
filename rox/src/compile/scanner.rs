use crate::compile::token::Kind;
use crate::compile::token::Token;

// a Scanner struct must not outlive the source string it points to.
#[derive(Debug, Default)]
pub struct Scanner<'src> {
    pub source: &'src str,
    start: usize,
    current: usize,
    line: u32,
}

impl<'src> Scanner<'src> {
    pub fn new(source_: &'src str) -> Self {
        Self {
            source: source_,
            start: 0,
            current: 0,
            line: 1,
        }
    }

    pub fn scan_token(&mut self) -> Option<Token<'src>> {
        self.skip_whitespace();
        self.start = self.current;

        if self.is_at_end() {
            return Some(self.make_token(Kind::EOF));
        }

        let ch: char = self.advance();

        if ch.is_ascii_digit() {
            return Some(self.number());
        }

        if Self::is_alpha(ch) {
            return Some(self.identifier());
        }

        if ch == '/'
            && let Some('/') = self.peek()
        {
            self.skip_comment();
        }

        Some(match ch {
            '(' => self.make_token(Kind::LeftParen),
            ')' => self.make_token(Kind::RightParen),
            '{' => self.make_token(Kind::LeftBrace),
            '}' => self.make_token(Kind::RightBrace),
            '[' => self.make_token(Kind::LeftSqBracket),
            ']' => self.make_token(Kind::RightSqBracket),
            ';' => self.make_token(Kind::SemiColon),
            ',' => self.make_token(Kind::Comma),
            '.' => self.make_token(Kind::Dot),
            '-' => self.make_token(Kind::Minus),
            '+' => self.make_token(Kind::Plus),
            '*' => self.make_token(Kind::Star),
            '/' => self.make_token(Kind::Slash),
            '!' => {
                if self.match_next_char('=') {
                    self.make_token(Kind::BangEquals)
                } else {
                    self.make_token(Kind::Bang)
                }
            }
            '=' => {
                if self.match_next_char('=') {
                    self.make_token(Kind::EqualEquals)
                } else {
                    self.make_token(Kind::Equal)
                }
            }
            '<' => {
                if self.match_next_char('=') {
                    self.make_token(Kind::LessEqual)
                } else {
                    self.make_token(Kind::Less)
                }
            }
            '>' => {
                if self.match_next_char('=') {
                    self.make_token(Kind::GreaterEqual)
                } else {
                    self.make_token(Kind::Greater)
                }
            }
            '"' => self.string(),
            _ => self.error_token("Unexpected character."),
        })
    }

    fn identifier(&mut self) -> Token<'src> {
        while self
            .peek()
            .is_some_and(|ch| Self::is_alpha(ch) || ch.is_ascii_digit() || ch == ':')
        {
            // allow ::qualifier for native functions.
            self.advance();
        }
        let kind = self.identifier_type();
        self.make_token(kind)
    }

    // associated function: analogous to Java's static methods.
    fn is_alpha(ch: char) -> bool {
        ch == '_' || ch.is_alphabetic()
    }

    fn identifier_type(&mut self) -> Kind {
        let text = &self.source[self.start..self.current];
        match text {
            "and" => Kind::And,
            "or" => Kind::Or,
            "this" => Kind::This,
            "class" => Kind::Class,
            "else" => Kind::Else,
            "if" => Kind::If,
            "nil" => Kind::Nil,
            "print" => Kind::Print,
            "return" => Kind::Return,
            "super" => Kind::Super,
            "var" => Kind::Var,
            "while" => Kind::While,
            "for" => Kind::For,
            "const" => Kind::Const,
            "fun" => Kind::Fun,
            "true" => Kind::True,
            "false" => Kind::False,
            _ => Kind::Identifier,
        }
    }

    fn number(&mut self) -> Token<'src> {
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                self.advance();
            } else {
                break;
            }
        }

        if let Some('.') = self.peek() {
            let nxt = self.source.as_bytes()[self.current + 1] as char;
            if nxt.is_ascii_digit() {
                self.advance(); // consume '.'
                self.advance(); // consume 'nxt'
                while let Some(ch) = self.peek() {
                    if ch.is_ascii_digit() {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
        }

        self.make_token(Kind::Number)
    }

    fn match_next_char(&mut self, expect: char) -> bool {
        if self.is_at_end() || expect != (self.source.as_bytes()[self.current] as char) {
            false
        } else {
            self.current += 1;
            true
        }
    }

    fn skip_comment(&mut self) {
        loop {
            match self.peek() {
                Some('\n') => {
                    self.line += 1;
                    break;
                }
                Some(_) => {
                    self.advance();
                }
                _ => break,
            }
        }
    }

    fn skip_whitespace(&mut self) {
        loop {
            let ch: Option<char> = self.peek();
            match ch {
                Some(' ' | '\r' | '\t') => {
                    let _ = self.advance();
                }
                Some('\n') => {
                    let _ = self.advance();
                    self.line += 1;
                }
                Some('/') => {
                    if let Some('/') = self.source[self.current + 1..].chars().next() {
                        while self.peek().unwrap() != '\n' && !self.is_at_end() {
                            let _ = self.advance();
                        }
                    } else {
                        return;
                    }
                }
                _ => break,
            }
        }
    }

    fn string(&mut self) -> Token<'src> {
        while self.peek().unwrap() != '"' && !self.is_at_end() {
            if self.peek().unwrap() == '\n' {
                self.line += 1;
            }
            let _ = self.advance();
        }
        if self.is_at_end() {
            return self.error_token("Unterminated string found.");
        }
        // consume terminating '"'
        self.advance();
        self.make_token(Kind::String)
    }

    fn peek(&self) -> Option<char> {
        self.source[self.current..].chars().next()
    }

    // NOTE: On why using the Iterator to get the next char is efficient
    // Rust does not allocate: Tiny Struct Chars { ptr ,end } (2 pointers on the stack)
    // Cost per call: no heap allcoation, no copying, just a few instructions,
    fn advance(&mut self) -> char {
        // Cleaner and faster is using byte scanning, Lox only uses ascii
        // let current = self.source[self.current..].chars().next();
        let b = self.source.as_bytes()[self.current];
        self.current += 1;
        b as char
    }

    fn is_at_end(&self) -> bool {
        self.current >= self.source.len()
    }

    fn make_token(&self, kind: Kind) -> Token<'src> {
        Token {
            kind,
            lexeme: &self.source[self.start..self.current],
            line: self.line,
        }
    }

    // lifetime of Token must be enclosed by msg's i.e
    // msg cannot be 'dropped' before Token.
    // ? Good memory model a combination of C code ::
    // ? char* start and int length is a perfect candidate for a
    // ? &str
    fn error_token(&self, msg: &'static str) -> Token<'src> {
        Token {
            kind: Kind::Error,
            lexeme: msg,
            line: self.line,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_boolean_literals() {
        let mut scanner = Scanner::new("true false");
        assert_eq!(scanner.scan_token().unwrap().kind, Kind::True);
        assert_eq!(scanner.scan_token().unwrap().kind, Kind::False);
    }
}
