//! Rechner für die Suche: „12*(3+4)“, „2^10“, „15 % von 80“ ist nicht nötig – Grundrechenarten,
//! Klammern, Potenzen und Prozent. Dezimalkomma und -punkt werden beide akzeptiert.

pub fn eval(input: &str) -> Option<f64> {
    let s: Vec<char> = input.chars().filter(|c| !c.is_whitespace()).map(|c| match c {
        ',' => '.',
        '×' | 'x' => '*',
        '÷' | ':' => '/',
        c => c,
    }).collect();
    // Nur rechnen, wenn ein Operator vorkommt – sonst wäre jede Zahl ein „Treffer“.
    if s.is_empty() || !s.iter().any(|c| "+-*/^%(".contains(*c)) || !s.iter().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if s.iter().any(|c| !(c.is_ascii_digit() || "+-*/^%().".contains(*c))) {
        return None;
    }
    let mut p = P { s: &s, i: 0 };
    let v = p.sum()?;
    if p.i != s.len() || !v.is_finite() {
        return None;
    }
    Some(v)
}

pub fn format(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        let mut s = format!("{}", v as i64);
        // Tausenderpunkte
        let neg = s.starts_with('-');
        if neg {
            s.remove(0);
        }
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push('.');
            }
            out.push(c);
        }
        if neg {
            out.insert(0, '-');
        }
        out
    } else {
        let s = format!("{:.10}", v);
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.replace('.', ",")
    }
}

struct P<'a> {
    s: &'a [char],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        while let Some(c) = self.peek() {
            match c {
                '+' => {
                    self.i += 1;
                    v += self.product()?;
                }
                '-' => {
                    self.i += 1;
                    v -= self.product()?;
                }
                _ => break,
            }
        }
        Some(v)
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c) = self.peek() {
            match c {
                '*' => {
                    self.i += 1;
                    v *= self.power()?;
                }
                '/' => {
                    self.i += 1;
                    let d = self.power()?;
                    if d == 0.0 {
                        return None;
                    }
                    v /= d;
                }
                _ => break,
            }
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.peek() == Some('^') {
            self.i += 1;
            let e = self.power()?; // rechtsassoziativ
            return Some(b.powf(e));
        }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some('-') => {
                self.i += 1;
                Some(-self.unary()?)
            }
            Some('+') => {
                self.i += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Option<f64> {
        let mut v = self.atom()?;
        while self.peek() == Some('%') {
            self.i += 1;
            v /= 100.0;
        }
        Some(v)
    }
    fn atom(&mut self) -> Option<f64> {
        if self.peek() == Some('(') {
            self.i += 1;
            let v = self.sum()?;
            if self.peek() != Some(')') {
                return None;
            }
            self.i += 1;
            return Some(v);
        }
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' {
                self.i += 1;
            } else {
                break;
            }
        }
        self.s[start..self.i].iter().collect::<String>().parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rechnet() {
        assert_eq!(eval("12*(3+4)"), Some(84.0));
        assert_eq!(eval("2^10"), Some(1024.0));
        assert_eq!(eval("1,5+1"), Some(2.5));
        assert_eq!(eval("50%"), Some(0.5));
        assert_eq!(eval("1/0"), None);
        assert_eq!(eval("terminal"), None);
        assert_eq!(eval("42"), None);
        assert_eq!(format(1234567.0), "1.234.567");
        assert_eq!(format(2.5), "2,5");
    }
}
