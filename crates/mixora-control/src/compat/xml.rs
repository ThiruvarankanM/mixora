use std::fmt::Write;

#[derive(Debug, Default)]
pub(super) struct Node {
    pub name: &'static str,
    pub attrs: Vec<(&'static str, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    pub fn attr(mut self, name: &'static str, value: impl ToString) -> Self {
        self.attrs.push((name, value.to_string()));
        self
    }

    #[allow(clippy::needless_pass_by_value)]
    pub fn text(mut self, text: impl ToString) -> Self {
        self.text = text.to_string();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Self>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn write(&self, out: &mut String) {
        let _ = write!(out, "<{}", self.name);
        for (name, value) in &self.attrs {
            let _ = write!(out, " {name}=\"");
            escape(value, out);
            out.push('"');
        }
        if self.text.is_empty() && self.children.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        escape(&self.text, out);
        for child in &self.children {
            child.write(out);
        }
        let _ = write!(out, "</{}>", self.name);
    }

    /// Follows a path such as `vmix/inputs/input[1]/@title` or `inputs/input[@key='x']`.
    pub fn find(&self, path: &str) -> Option<String> {
        let mut steps = split(path.trim_matches('/')).into_iter().peekable();
        steps.next_if_eq(&self.name);
        let mut node = self;
        for step in steps {
            if let Some(attr) = step.strip_prefix('@') {
                return node.get(attr).map(str::to_owned);
            }
            node = node.child(step)?;
        }
        Some(node.text.clone())
    }

    fn get(&self, attr: &str) -> Option<&str> {
        let found = self.attrs.iter().find(|(name, _)| *name == attr)?;
        Some(&found.1)
    }

    fn child(&self, step: &str) -> Option<&Self> {
        let (name, filter) = match step.split_once('[') {
            Some((name, rest)) => (name, Some(rest.strip_suffix(']')?.trim())),
            None => (step, None),
        };
        let mut named = self.children.iter().filter(|c| c.name == name);
        let Some(filter) = filter else {
            return named.next();
        };
        if let Some((attr, value)) = filter.strip_prefix('@').and_then(|f| f.split_once('=')) {
            let value = value.trim().trim_matches(['\'', '"']);
            return named.find(|c| c.get(attr.trim()) == Some(value));
        }
        named.nth(filter.parse::<usize>().ok()?.checked_sub(1)?)
    }
}

/// Splits at slashes outside `[...]`, where a name may hold one.
fn split(path: &str) -> Vec<&str> {
    let mut inside = false;
    path.split(|c| {
        match c {
            '[' => inside = true,
            ']' => inside = false,
            _ => {}
        }
        c == '/' && !inside
    })
    .collect()
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            // XML 1.0 has no way to write other control characters.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Node {
        let input = |n: u32, title: &str| {
            Node::new("input")
                .attr("number", n)
                .attr("title", title)
                .children([Node::new("text").attr("name", "A/B").text(format!("t{n}"))])
        };
        Node::new("vmix").children([
            Node::new("active").text(2),
            Node::new("inputs").children([input(1, "One"), input(2, "<Two> & \"2\"\n")]),
        ])
    }

    #[test]
    fn special_characters_are_escaped() {
        let mut out = String::new();
        sample().write(&mut out);
        assert!(out.starts_with("<vmix><active>2</active><inputs><input number=\"1\""));
        assert!(out.contains("title=\"&lt;Two&gt; &amp; &quot;2&quot;&#10;\""));
        assert!(out.ends_with("</vmix>"));
        out.clear();
        escape("a\u{1}b", &mut out);
        assert_eq!(out, "ab");
    }

    #[test]
    fn paths_find_text_and_attributes() {
        let node = sample();
        for (path, expected) in [
            ("vmix/active", Some("2")),
            ("/vmix/active", Some("2")),
            ("active", Some("2")),
            ("vmix/inputs/input/@title", Some("One")),
            ("vmix/inputs/input[2]/@number", Some("2")),
            ("vmix/inputs/input[@number='2']/text", Some("t2")),
            ("vmix/inputs/input[2]/text[@name=\"A/B\"]", Some("t2")),
            ("vmix/inputs/input[0]/@title", None),
            ("vmix/inputs/input[3]/@title", None),
            ("vmix/inputs/input[1", None),
            ("vmix/nothing", None),
        ] {
            assert_eq!(node.find(path).as_deref(), expected, "{path}");
        }
    }
}
