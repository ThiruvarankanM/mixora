use std::fmt::Display;
use std::io::Cursor;

use calamine::{Data, ExcelDateTime, Reader, Sheets};
use chrono::Timelike;
use mixora_core::Table;

use crate::DataError;

/// The first row names the columns, or else they are A, B, C.
pub(crate) fn with_header(mut rows: Vec<Vec<String>>, header: bool) -> Table {
    // Google adds empty columns.
    for row in &mut rows {
        let used = row.iter().rposition(|cell| !cell.is_empty());
        row.truncate(used.map_or(0, |last| last + 1));
    }
    while rows
        .last()
        .is_some_and(|row| row.iter().all(String::is_empty))
    {
        rows.pop();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut names = if header && !rows.is_empty() {
        rows.remove(0)
    } else {
        Vec::new()
    };
    names.resize(width, String::new());
    for (index, name) in names.iter_mut().enumerate() {
        if name.trim().is_empty() {
            *name = letters(index);
        }
    }
    Table {
        columns: names,
        rows,
    }
}

fn letters(index: usize) -> String {
    let last = char::from(b'A' + u8::try_from(index % 26).unwrap_or(0));
    match index / 26 {
        0 => last.to_string(),
        before => letters(before - 1) + &last.to_string(),
    }
}

pub(crate) fn csv(text: &str, header: bool) -> Result<Table, DataError> {
    let mut reader = ::csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter(text))
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for record in reader.records().take(Table::MAX_ROWS + 1) {
        let record = record.map_err(|error| invalid("CSV", &error))?;
        let cells = record.iter().take(Table::MAX_COLUMNS);
        rows.push(cells.map(str::to_owned).collect());
    }
    Ok(with_header(rows, header))
}

/// Spreadsheets write semicolons where a comma is part of a number.
fn delimiter(text: &str) -> u8 {
    let mut quoted = false;
    let mut counts = [(b',', 0), (b';', 0), (b'\t', 0)];
    for byte in text.bytes() {
        match byte {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => break,
            _ if quoted => {}
            _ => {
                for (delimiter, count) in &mut counts {
                    *count += u32::from(byte == *delimiter);
                }
            }
        }
    }
    let [comma, others @ ..] = counts;
    let best = others.into_iter().fold(
        comma,
        |best, other| {
            if other.1 > best.1 { other } else { best }
        },
    );
    best.0
}

fn invalid(kind: &'static str, error: &impl Display) -> DataError {
    DataError::Invalid {
        kind,
        message: error.to_string(),
    }
}

pub(crate) fn excel(bytes: &[u8], sheet: &str, header: bool) -> Result<Table, DataError> {
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes))
        .map_err(|error| invalid("Excel", &error))?;
    let sheet = sheet.trim();
    let names = book.sheet_names();
    let name = if sheet.is_empty() {
        names.first()
    } else {
        names
            .iter()
            .find(|n| n.to_lowercase() == sheet.to_lowercase())
    };
    let name = name.ok_or_else(|| DataError::NoPart(sheet.into()))?.clone();
    let mut rows = Vec::new();
    // One cell far down a sheet would make a whole grid of it fill the memory.
    if let Sheets::Xlsx(book) = &mut book {
        let mut cells = book
            .worksheet_cells_reader(&name)
            .map_err(|error| invalid("Excel", &error))?;
        while let Some(cell) = cells
            .next_cell()
            .map_err(|error| invalid("Excel", &error))?
        {
            let value = Data::from(cell.get_value().clone());
            put(&mut rows, cell.get_position(), shown(&value));
        }
    } else {
        let range = book
            .worksheet_range(&name)
            .map_err(|error| invalid("Excel", &error))?;
        let (top, left) = range.start().unwrap_or_default();
        for (row, column, value) in range.used_cells() {
            let place =
                |start: u32, at: usize| start.saturating_add(u32::try_from(at).unwrap_or(u32::MAX));
            put(
                &mut rows,
                (place(top, row), place(left, column)),
                shown(value),
            );
        }
    }
    let first = rows.iter().position(|row: &Vec<String>| !row.is_empty());
    rows.drain(..first.unwrap_or(0));
    Ok(with_header(rows, header))
}

fn put(rows: &mut Vec<Vec<String>>, (row, column): (u32, u32), text: String) {
    let (row, column) = (row as usize, column as usize);
    if text.is_empty() || row > Table::MAX_ROWS || column >= Table::MAX_COLUMNS {
        return;
    }
    if rows.len() <= row {
        rows.resize(row + 1, Vec::new());
    }
    let cells = &mut rows[row];
    if cells.len() <= column {
        cells.resize(column + 1, String::new());
    }
    cells[column] = text;
}

fn shown(value: &Data) -> String {
    match value {
        Data::Int(number) => number.to_string(),
        // 0.1 + 0.2 is 0.3 in a spreadsheet.
        Data::Float(number) => format!("{number:.14e}")
            .parse::<f64>()
            .map_or_else(|_| number.to_string(), |number| number.to_string()),
        Data::String(text) | Data::DurationIso(text) => text.clone(),
        Data::Bool(yes) => yes.to_string(),
        Data::DateTime(time) => moment(time),
        Data::DateTimeIso(time) => time.replace('T', " "),
        Data::Error(error) => error.to_string(),
        Data::Empty => String::new(),
    }
}

fn moment(time: &ExcelDateTime) -> String {
    if time.is_duration() {
        let seconds = time
            .as_duration()
            .map_or(0, |time| (time.num_milliseconds() + 500) / 1000);
        return format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
    }
    let half = chrono::Duration::milliseconds(500);
    let Some(at) = time
        .as_datetime()
        .and_then(|at| at.checked_add_signed(half))
    else {
        return time.as_f64().to_string();
    };
    let clock = if at.second() == 0 {
        "%H:%M"
    } else {
        "%H:%M:%S"
    };
    let day = time.as_f64() >= 1.0;
    let midnight = at.num_seconds_from_midnight() == 0;
    let format = match (day, midnight) {
        (true, true) => "%Y-%m-%d".to_owned(),
        (true, false) => format!("%Y-%m-%d {clock}"),
        (false, _) => clock.to_owned(),
    };
    at.format(&format).to_string()
}

#[cfg(test)]
mod tests {
    use calamine::ExcelDateTimeType;

    use super::*;

    #[test]
    fn a_table_is_read_with_any_usual_separator() {
        for text in [
            "Team,Points\nLions,3\n\"Red, White\",\"1\n2\"\n",
            "Team;Points\r\nLions;3\r\n\"Red, White\";\"1\n2\"\r\n",
            "Team\tPoints\nLions\t3\nRed, White\t\"1\n2\"",
        ] {
            let table = csv(text, true).unwrap();
            assert_eq!(table.columns, ["Team", "Points"]);
            assert_eq!(table.rows, [["Lions", "3"], ["Red, White", "1\n2"]]);
        }
        assert_eq!(delimiter("\"a;b;c\",d"), b',');
    }

    #[test]
    fn columns_without_a_name_get_a_letter() {
        let table = csv("Team,,\nLions,3,x,y\n,,,\n", true).unwrap();
        assert_eq!(table.columns, ["Team", "B", "C", "D"]);
        assert_eq!(table.rows, [["Lions", "3", "x", "y"]]);
        let table = csv("Team,,\nLions,,\n", true).unwrap();
        assert_eq!(table.columns, ["Team"]);
        let table = csv("Lions,3", false).unwrap();
        assert_eq!(table.columns, ["A", "B"]);
        assert_eq!(table.rows, [["Lions", "3"]]);
        assert_eq!([25, 26, 701, 702].map(letters), ["Z", "AA", "ZZ", "AAA"]);
    }

    #[test]
    fn cells_look_as_in_the_spreadsheet() {
        let time = |value, kind| shown(&Data::DateTime(ExcelDateTime::new(value, kind, false)));
        let (at, long) = (ExcelDateTimeType::DateTime, ExcelDateTimeType::TimeDelta);
        assert_eq!(time(46380.0, at), "2026-12-24");
        assert_eq!(time(46380.75, at), "2026-12-24 18:00");
        assert_eq!(time(0.395_833_333_333, at), "09:30");
        assert_eq!(time(1.5, long), "36:00:00");
        assert_eq!(shown(&Data::Float(0.1 + 0.2)), "0.3");
        assert_eq!(shown(&Data::Float(12.0)), "12");
    }

    #[test]
    fn a_far_away_cell_does_not_fill_the_memory() {
        let mut rows = Vec::new();
        put(&mut rows, (1_048_575, 0), "x".into());
        put(&mut rows, (0, 16_383), "x".into());
        assert_eq!(rows, Vec::<Vec<String>>::new());
        put(&mut rows, (1, 1), "x".into());
        assert_eq!(rows, [vec![], vec![String::new(), "x".into()]]);
    }
}
