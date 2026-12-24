use std::path::{Path, PathBuf};
use std::thread;

use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_diagnostics::Diagnostics;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{TransformOptions, Transformer};

use crate::javascript::Place;

/// The compiler goes one level down for each bracket. Only what is needed becomes real memory.
const STACK: usize = 512 * 1024 * 1024;

#[derive(Debug)]
pub struct Compiled {
    pub code: String,
    /// Places in the code, in order, with the line each came from.
    lines: Vec<(Place, u32)>,
}

impl Compiled {
    pub fn original(&self, place: Place) -> Option<Place> {
        let after = self.lines.partition_point(|(other, _)| *other <= place);
        let (_, line) = self.lines.get(after.checked_sub(1)?)?;
        Some(Place {
            line: *line,
            ..place
        })
    }
}

/// Takes the types away. They are not checked.
pub fn to_javascript(code: &str) -> Result<Compiled, String> {
    let builder = thread::Builder::new().stack_size(STACK);
    thread::scope(|scope| {
        let thread = builder.spawn_scoped(scope, || compile(code));
        let compiled = thread.map_err(|e| e.to_string())?.join();
        compiled.map_err(|_| "this script cannot be read".to_owned())?
    })
}

fn compile(code: &str) -> Result<Compiled, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::ts().with_module(true)).parse();
    check(code, &parsed.diagnostics)?;
    let mut program = parsed.program;
    let checked = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_enum_eval(true)
        .build(&program);
    check(code, &checked.diagnostics)?;
    let scoping = checked.semantic.into_scoping();
    let options = TransformOptions::default();
    let transformed = Transformer::new(&allocator, Path::new("script.ts"), &options)
        .build_with_scoping(scoping, &mut program);
    check(code, &transformed.diagnostics)?;
    let options = CodegenOptions {
        source_map_path: Some(PathBuf::from("script.ts")),
        ..CodegenOptions::default()
    };
    let made = Codegen::new().with_options(options).build(&program);
    let map = made.map.ok_or("this script cannot be read")?;
    let lines = map.get_tokens().map(|token| {
        let place = Place {
            line: token.get_dst_line() + 1,
            column: token.get_dst_col() + 1,
        };
        (place, token.get_src_line() + 1)
    });
    Ok(Compiled {
        lines: lines.collect(),
        code: made.code,
    })
}

fn check(code: &str, diagnostics: &Diagnostics) -> Result<(), String> {
    let Some(error) = diagnostics.errors().next() else {
        return Ok(());
    };
    let start = error.labels.first().map(|label| label.offset() as usize);
    let before = start.and_then(|start| code.get(..start));
    Err(match before {
        Some(before) => format!("line {}: {}", before.split('\n').count(), error.message),
        None => error.message.to_string(),
    })
}
