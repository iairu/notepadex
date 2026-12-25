//! What is read of a WebAssembly module: its sections, with the functions
//! numbered as the module does (the imported ones first).

use crate::Result;
use std::collections::HashMap;
use std::ops::Range;
use wasmparser::{
    CompositeInnerType, ConstExpr, Data, DataKind, Element, Export, FuncType, FunctionBody, Global,
    Import, KnownCustom, MemoryType, Name, Operator, Parser, Payload, Table, TypeRef,
};

#[derive(Default)]
pub struct Module<'a> {
    pub types: Vec<FuncType>,
    pub imports: Vec<Import<'a>>,
    /// The type of every function, imported ones first.
    pub functions: Vec<u32>,
    pub imported_functions: usize,
    pub imported_globals: usize,
    pub tables: Vec<Table<'a>>,
    pub memories: Vec<MemoryType>,
    pub globals: Vec<Global<'a>>,
    pub exports: Vec<Export<'a>>,
    pub start: Option<u32>,
    pub elements: Vec<Element<'a>>,
    pub bodies: Vec<FunctionBody<'a>>,
    pub data: Vec<Data<'a>>,
    /// Where the contents of the code and data sections start in the file,
    /// and which section each is.
    pub code_at: (u32, usize),
    pub data_at: (u32, usize),
    /// The names of the functions, by number.
    pub names: HashMap<u32, &'a str>,
    pub customs: Vec<wasmparser::CustomSectionReader<'a>>,
}

impl<'a> Module<'a> {
    pub fn read(wasm: &'a [u8]) -> Result<Module<'a>> {
        let m = Module::sections(wasm)?;
        if m.memories.len() != 1 {
            return Err("it does not have one memory of its own".into());
        }
        if m.imports
            .iter()
            .any(|i| !matches!(i.ty, TypeRef::Func(_) | TypeRef::Global(_)))
        {
            return Err("it imports more than functions and globals".into());
        }
        Ok(m)
    }

    /// A part that this program wrote: it has no memory.
    #[cfg(test)]
    pub fn read_part(wasm: &'a [u8]) -> Result<Module<'a>> {
        Module::sections(wasm)
    }

    fn sections(wasm: &'a [u8]) -> Result<Module<'a>> {
        let mut m = Module::default();
        let mut section = 0;
        for payload in Parser::new(0).parse_all(wasm) {
            let payload = payload?;
            if matches!(
                payload,
                Payload::Version { .. } | Payload::CodeSectionEntry(_)
            ) {
                if let Payload::CodeSectionEntry(body) = payload {
                    m.bodies.push(body);
                }
                continue;
            }
            match payload {
                Payload::TypeSection(r) => {
                    for group in r {
                        for ty in group?.into_types() {
                            match ty.composite_type.inner {
                                CompositeInnerType::Func(f) => m.types.push(f),
                                _ => return Err("a type that is not a function's".into()),
                            }
                        }
                    }
                }
                Payload::ImportSection(r) => {
                    for import in r.into_imports() {
                        let import = import?;
                        match import.ty {
                            TypeRef::Func(ty) => m.functions.push(ty),
                            TypeRef::Global(_) => m.imported_globals += 1,
                            _ => {}
                        }
                        m.imports.push(import);
                    }
                    m.imported_functions = m.functions.len();
                }
                Payload::FunctionSection(r) => {
                    for ty in r {
                        m.functions.push(ty?);
                    }
                }
                Payload::TableSection(r) => {
                    m.tables = r.into_iter().collect::<std::result::Result<_, _>>()?
                }
                Payload::MemorySection(r) => {
                    m.memories = r.into_iter().collect::<std::result::Result<_, _>>()?
                }
                Payload::GlobalSection(r) => {
                    m.globals = r.into_iter().collect::<std::result::Result<_, _>>()?
                }
                Payload::ExportSection(r) => {
                    m.exports = r.into_iter().collect::<std::result::Result<_, _>>()?
                }
                Payload::StartSection { func, .. } => m.start = Some(func),
                Payload::ElementSection(r) => {
                    m.elements = r.into_iter().collect::<std::result::Result<_, _>>()?
                }
                Payload::CodeSectionStart {
                    unchecked_range: range,
                    ..
                } => m.code_at = (range.start as u32, section),
                Payload::DataSection(r) => {
                    m.data_at = (r.range().start as u32, section);
                    m.data = r.into_iter().collect::<std::result::Result<_, _>>()?;
                }
                Payload::DataCountSection { .. } => {}
                Payload::CustomSection(c) => {
                    if let KnownCustom::Name(names) = c.as_known() {
                        for part in names {
                            if let Name::Function(map) = part? {
                                for naming in map {
                                    let naming = naming?;
                                    m.names.insert(naming.index, naming.name);
                                }
                            }
                        }
                    }
                    m.customs.push(c);
                }
                Payload::End(_) => break,
                other => return Err(format!("a section that is not expected: {other:?}").into()),
            }
            section += 1;
        }
        Ok(m)
    }

    /// The type of the function `f`.
    pub fn type_of(&self, f: u32) -> &FuncType {
        &self.types[self.functions[f as usize] as usize]
    }

    /// The bytes the memory starts with: the segments, by address.
    pub fn segments(&self) -> Result<Vec<(u32, &'a [u8])>> {
        self.data
            .iter()
            .map(|d| match &d.kind {
                DataKind::Active {
                    memory_index: 0,
                    offset_expr,
                } => Ok((constant(offset_expr)?, d.data)),
                _ => Err("a data segment that is not put into the memory at the start".into()),
            })
            .collect()
    }

    /// Where in the file the bytes of the segment `i` are.
    pub fn segment_range(&self, i: usize) -> Range<usize> {
        let d = &self.data[i];
        let end = d.range.end as usize;
        end - d.data.len()..end
    }
}

/// The number that a constant expression is.
pub fn constant(expr: &ConstExpr) -> Result<u32> {
    match expr.get_operators_reader().read()? {
        Operator::I32Const { value } => Ok(value as u32),
        _ => Err("an address that is not a plain number".into()),
    }
}
