use std::collections::{HashMap, VecDeque};

use mixora_core::Table;
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::Value;

use crate::{DataError, sheet};

type Fields = Vec<(String, String)>;

/// Rows with different fields still make one table.
fn table(rows: impl Iterator<Item = Fields>) -> Table {
    let mut table = Table::default();
    let mut places = HashMap::new();
    for fields in rows.take(Table::MAX_ROWS) {
        let mut row = Vec::new();
        for (name, text) in fields {
            let place = *places.entry(name).or_insert_with_key(|name| {
                table.columns.push(name.clone());
                table.columns.len() - 1
            });
            if place >= Table::MAX_COLUMNS {
                continue;
            }
            if row.len() <= place {
                row.resize(place + 1, String::new());
            }
            row[place] = text;
        }
        table.rows.push(row);
    }
    table.columns.truncate(Table::MAX_COLUMNS);
    table
}

fn joined(before: &str, name: &str) -> String {
    match (before, name) {
        ("", name) => name.to_owned(),
        (before, "") => before.to_owned(),
        _ => format!("{before}.{name}"),
    }
}

pub(crate) fn json(text: &str, part: &str, header: bool) -> Result<Table, DataError> {
    let root: Value = serde_json::from_str(text).map_err(|error| DataError::Invalid {
        kind: "JSON",
        message: error.to_string(),
    })?;
    let mut at = &root;
    for name in part
        .split('.')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let next = match at {
            Value::Array(items) => name.parse().ok().and_then(|index: usize| items.get(index)),
            _ => at.get(name),
        };
        at = next.ok_or_else(|| DataError::NoPart(part.into()))?;
    }
    let Some(items) = list(at) else {
        return Ok(table(std::iter::once(fields(at))));
    };
    if !items.is_empty() && items.iter().all(Value::is_array) {
        let cells = |row: &Value| {
            let row = row.as_array().into_iter().flatten();
            row.take(Table::MAX_COLUMNS).map(shown).collect()
        };
        let rows = items.iter().take(Table::MAX_ROWS + 1).map(cells).collect();
        return Ok(sheet::with_header(rows, header));
    }
    Ok(table(items.iter().map(fields)))
}

/// The value itself, or the nearest list of objects in it.
fn list(value: &Value) -> Option<&Vec<Value>> {
    if let Value::Array(items) = value {
        return Some(items);
    }
    let mut waiting = VecDeque::from([value]);
    while let Some(value) = waiting.pop_front() {
        for member in value.as_object()?.values() {
            match member {
                Value::Array(items) if items.iter().any(Value::is_object) => return Some(items),
                Value::Object(_) => waiting.push_back(member),
                _ => {}
            }
        }
    }
    None
}

fn fields(row: &Value) -> Fields {
    let mut fields = Vec::new();
    match row {
        Value::Object(_) => flatten("", row, &mut fields),
        _ => fields.push(("Value".into(), shown(row))),
    }
    fields
}

fn flatten(before: &str, value: &Value, fields: &mut Fields) {
    if let Value::Object(members) = value {
        for (name, member) in members {
            flatten(&joined(before, name), member, fields);
        }
    } else {
        fields.push((before.to_owned(), shown(value)));
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) if !items.iter().any(|item| item.is_object() || item.is_array()) => {
            items.iter().map(shown).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

pub(crate) fn xml(text: &str, part: &str) -> Result<Table, DataError> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let document =
        Document::parse_with_options(text, options).map_err(|error| DataError::Invalid {
            kind: "XML",
            message: error.to_string(),
        })?;
    let root = document.root_element();
    let feed = matches!(root.tag_name().name(), "rss" | "feed" | "RDF");
    let rows = if !part.trim().is_empty() {
        named(root, part)?
    } else if feed {
        root.descendants()
            .filter(|node| matches!(node.tag_name().name(), "item" | "entry"))
            .collect()
    } else {
        repeated(root)
    };
    Ok(table(rows.into_iter().map(|row| {
        let mut fields = Vec::new();
        read("", row, row.tag_name().namespace(), &mut fields);
        if feed {
            for (_, text) in &mut fields {
                *text = plain(text);
            }
        }
        fields
    })))
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn has_parts(node: Node) -> bool {
    children(node).next().is_some() || node.attributes().len() > 0
}

fn named<'a, 'input>(
    root: Node<'a, 'input>,
    part: &str,
) -> Result<Vec<Node<'a, 'input>>, DataError> {
    let mut found = vec![root];
    let names = part.split(['.', '/']).map(str::trim);
    for (index, name) in names.filter(|name| !name.is_empty()).enumerate() {
        if index == 0 && root.tag_name().name() == name {
            continue;
        }
        found = found
            .into_iter()
            .flat_map(children)
            .filter(|node| node.tag_name().name() == name)
            .collect();
    }
    match found[..] {
        [] => Err(DataError::NoPart(part.into())),
        // The path can also name what holds the rows.
        [one] => {
            let inner: Vec<_> = children(one).collect();
            let alike = inner
                .windows(2)
                .all(|two| two[0].tag_name() == two[1].tag_name());
            let rows = alike && (inner.len() > 1 || inner.iter().any(|node| has_parts(*node)));
            Ok(if rows { inner } else { found })
        }
        _ => Ok(found),
    }
}

/// The nearest elements that come more than once.
fn repeated<'a, 'input>(root: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    let key = |node: Node<'a, 'input>| (node.tag_name().namespace(), node.tag_name().name());
    let mut waiting = VecDeque::from([root]);
    while let Some(node) = waiting.pop_front() {
        let mut counts = HashMap::new();
        for child in children(node) {
            *counts.entry(key(child)).or_insert(0) += 1;
        }
        if let Some(first) = children(node).find(|child| counts[&key(*child)] > 1) {
            return children(node)
                .filter(|child| child.tag_name() == first.tag_name())
                .collect();
        }
        waiting.extend(children(node));
    }
    let mut only = root;
    loop {
        let mut inner = children(only);
        match (inner.next(), inner.next()) {
            (Some(child), None) if has_parts(child) => only = child,
            _ => return vec![only],
        }
    }
}

fn read(before: &str, node: Node, space: Option<&str>, fields: &mut Fields) {
    for attribute in node.attributes() {
        add(fields, joined(before, attribute.name()), attribute.value());
    }
    let text: String = node
        .children()
        .filter_map(|child| child.text().filter(|_| child.is_text()))
        .collect();
    if children(node).next().is_none() && !(before.is_empty() && text.trim().is_empty()) {
        let name = if before.is_empty() { "Text" } else { before };
        if !text.trim().is_empty() || node.attributes().len() == 0 {
            add(fields, name.to_owned(), text.trim());
        }
    }
    let own = |child: &Node| child.tag_name().namespace() == space;
    for child in children(node).filter(own) {
        read(
            &joined(before, child.tag_name().name()),
            child,
            space,
            fields,
        );
    }
    // A feed's own title comes before one that an extension adds.
    let known: Vec<_> = fields.iter().map(|(name, _)| name.clone()).collect();
    for child in children(node).filter(|child| !own(child)) {
        let name = joined(before, child.tag_name().name());
        if !known.contains(&name) {
            read(&name, child, child.tag_name().namespace(), fields);
        }
    }
}

fn add(fields: &mut Fields, name: String, text: &str) {
    match fields.iter_mut().find(|(known, _)| *known == name) {
        Some((_, before)) => {
            before.push_str(", ");
            before.push_str(text);
        }
        None => fields.push((name, text.to_owned())),
    }
}

/// Feeds put web page markup in their texts.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['<', '&']) {
        plain.push_str(&rest[..at]);
        rest = &rest[at..];
        let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!".contains(c));
        let (put, length) = if rest.starts_with('<') {
            match rest.find('>') {
                Some(end) if tag => (Some(' '), end + 1),
                _ => (Some('<'), 1),
            }
        } else {
            match rest
                .find(';')
                .and_then(|end| Some((entity(&rest[1..end])?, end + 1)))
            {
                Some((letter, length)) => (Some(letter), length),
                None => (Some('&'), 1),
            }
        };
        plain.extend(put);
        rest = &rest[length..];
    }
    plain.push_str(rest);
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(table: &Table) -> Vec<String> {
        let row = |row: &Vec<String>| row.join("|");
        std::iter::once(&table.columns)
            .chain(&table.rows)
            .map(row)
            .collect()
    }

    #[test]
    fn a_json_list_becomes_rows() {
        let list = r#"[{"team": "Lions", "score": {"now": 3, "ok": true}},
                       {"team": "Tigers", "tags": ["a", "b"], "score": null}]"#;
        let table = json(list, "", true).unwrap();
        assert_eq!(
            rows(&table),
            [
                "team|score.now|score.ok|tags|score",
                "Lions|3|true",
                "Tigers|||a, b|"
            ]
        );
        let inside = format!(r#"{{"ok": 1, "league": {{"name": "One", "teams": {list}}}}}"#);
        assert_eq!(json(&inside, "", true).unwrap(), table);
        assert_eq!(json(&inside, "league.teams", true).unwrap(), table);
        let one = json(&inside, "league.teams.1", true).unwrap();
        assert_eq!(rows(&one), ["team|tags|score", "Tigers|a, b|"]);
        assert_eq!(
            json(&inside, "league.players", true),
            Err(DataError::NoPart("league.players".into()))
        );
    }

    #[test]
    fn other_json_shapes_work_too() {
        let sheet = r#"[["Team", "Points"], ["Lions", 3]]"#;
        assert_eq!(
            rows(&json(sheet, "", true).unwrap()),
            ["Team|Points", "Lions|3"]
        );
        assert_eq!(rows(&json(sheet, "", false).unwrap())[0], "A|B");
        assert_eq!(
            rows(&json("[1, \"b\"]", "", true).unwrap()),
            ["Value", "1", "b"]
        );
        let one = r#"{"now": {"temp": 21.5}, "city": "Colombo"}"#;
        assert_eq!(
            rows(&json(one, "", true).unwrap()),
            ["now.temp|city", "21.5|Colombo"]
        );
        assert_eq!(rows(&json("[]", "", true).unwrap()), [""]);
        assert!(matches!(
            json("{", "", true),
            Err(DataError::Invalid { .. })
        ));
    }

    #[test]
    fn repeated_xml_elements_become_rows() {
        let text = r#"<league><name>One</name><teams>
            <team id="7"><name>Lions</name><coach><first>Ada</first></coach></team>
            <team id="8"><name>Tigers</name><color>red</color><color>blue</color></team>
            </teams></league>"#;
        let table = xml(text, "").unwrap();
        let expected = [
            "id|name|coach.first|color",
            "7|Lions|Ada",
            "8|Tigers||red, blue",
        ];
        assert_eq!(rows(&table), expected);
        for part in ["teams", "teams.team", "league/teams/team", "/league/teams"] {
            assert_eq!(rows(&xml(text, part).unwrap()), expected, "{part}");
        }
        assert_eq!(
            xml(text, "players"),
            Err(DataError::NoPart("players".into()))
        );
        let one = "<teams><team><name>Lions</name></team></teams>";
        assert_eq!(rows(&xml(one, "").unwrap()), ["name", "Lions"]);
        assert_eq!(rows(&xml(one, "teams").unwrap()), ["name", "Lions"]);
    }

    #[test]
    fn a_feed_gives_its_news() {
        let rss = r#"<?xml version="1.0"?><rss xmlns:media="http://m/"><channel>
            <title>News</title><item><media:title>Photo</media:title><title>Rain &amp;amp; wind</title>
            <description><![CDATA[<p>Heavy&nbsp;rain</p><p>2 < 3 &#8211; so</p>]]></description></item>
            <item><title>Sun</title></item></channel></rss>"#;
        assert_eq!(
            rows(&xml(rss, "").unwrap()),
            [
                "title|description",
                "Rain & wind|Heavy rain 2 < 3 – so",
                "Sun"
            ]
        );
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>News</title>
            <entry><title>Rain</title><link href="https://a/1"/></entry></feed>"#;
        assert_eq!(
            rows(&xml(atom, "").unwrap()),
            ["title|link.href", "Rain|https://a/1"]
        );
    }
}
