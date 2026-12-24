use mixora_core::{InputId, Show};

use super::state::key;

/// A function and its parameters, named without regard to case.
#[derive(Debug, Default)]
pub(super) struct Request {
    pub name: String,
    params: Vec<(String, String)>,
}

impl Request {
    pub fn new(name: &str, query: &str) -> Self {
        Self {
            name: name.to_ascii_lowercase(),
            params: parse(query),
        }
    }

    /// Reads `Function=Fade&Duration=1000`; `None` without a function.
    pub fn from_query(query: &str) -> Option<Self> {
        let mut request = Self::new("", query);
        request.name = request.get("function")?.to_ascii_lowercase();
        Some(request)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.params.iter().find(|(n, _)| n == name)?;
        Some(&found.1)
    }

    pub fn value(&self) -> Result<&str, String> {
        self.get("value").ok_or_else(|| "Value is missing".into())
    }

    pub fn names_input(&self) -> bool {
        !matches!(self.get("input"), None | Some("" | "0"))
    }

    /// The input it names by number, title or key. None or 0 is preview and -1 is program.
    pub fn input(&self, show: &Show) -> Result<InputId, String> {
        self.input_of(show, show.preview(), show.program())
    }

    pub fn input_of(
        &self,
        show: &Show,
        preview: Option<InputId>,
        program: Option<InputId>,
    ) -> Result<InputId, String> {
        let given = self.get("input").unwrap_or_default().trim();
        match given {
            "" | "0" => return preview.ok_or("nothing is in preview".into()),
            "-1" => return program.ok_or("nothing is on program".into()),
            _ => {}
        }
        let inputs = show.inputs();
        let numbered = given.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        numbered
            .and_then(|i| inputs.get(i))
            .or_else(|| inputs.iter().find(|i| i.name == given))
            .or_else(|| inputs.iter().find(|i| i.name.eq_ignore_ascii_case(given)))
            .or_else(|| {
                let wanted = given.trim_matches(['{', '}']).to_ascii_lowercase();
                inputs.iter().find(|i| key(i.id) == wanted)
            })
            .map(|i| i.id)
            .ok_or_else(|| format!("there is no input {given}"))
    }
}

fn parse(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            (decode(name).trim().to_ascii_lowercase(), decode(value))
        })
        .collect()
}

/// Clients often send plain text, so anything that is not an escape stays as it is.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let digit = |i: usize| char::from(*bytes.get(i)?).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let escape = (byte == b'%').then(|| Some(digit(i + 1)? * 16 + digit(i + 2)?));
        if let Some(code) = escape.flatten().and_then(|c| u8::try_from(c).ok()) {
            out.push(code);
            i += 3;
        } else {
            out.push(if byte == b'+' { b' ' } else { byte });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_are_decoded_leniently() {
        let request = Request::from_query(
            "function=SetText&INPUT=My name&Value=50% off %26+more%2&Other=%2b%3d5",
        )
        .unwrap();
        assert_eq!(request.name, "settext");
        assert_eq!(request.get("input"), Some("My name"));
        assert_eq!(request.value().unwrap(), "50% off & more%2");
        assert_eq!(request.get("other"), Some("+=5"));
        assert_eq!(request.get("mix"), None);
        assert!(Request::from_query("Input=1").is_none());
        assert_eq!(decode("%E2%82%AC é"), "€ é");
    }
}
