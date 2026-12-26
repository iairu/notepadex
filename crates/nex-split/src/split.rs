//! Writes the app and its parts.
//!
//! The app keeps a stub for every function that went into a part and is
//! called from outside of it. The stub asks for the part when it is not
//! there yet (`loadPart` of crates/notepadex/src/platform/parts.js), then
//! calls the function through a table of the app, where the part puts its
//! functions when it is started. The parts call the app and each other
//! through the same table, and use the app's memory, its other tables and
//! its globals. Their data goes to the addresses that it was linked for.

use crate::data;
use crate::module::Module;
use crate::plan::{plan, Plan};
use crate::Result;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::ops::Range;
use wasm_encoder::reencode::{utils, Error, Reencode};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, ElementSection, Elements, EntityType,
    ExportKind, ExportSection, Function, FunctionSection, GlobalSection, GlobalType, ImportSection,
    Instruction, MemorySection, NameMap, NameSection, RefType, TableSection, TableType,
    TypeSection, ValType,
};
use wasmparser::{ElementItems, ElementKind, Operator, TypeRef};

pub struct Split {
    pub app: Vec<u8>,
    pub parts: Vec<Part>,
    /// The largest data that the app keeps, and why.
    pub kept: Vec<String>,
    /// Changes with anything in the app or in the parts.
    pub id: String,
}

pub struct Part {
    pub wasm: Vec<u8>,
    pub about: String,
}

/// Splits `app`, which wasm-bindgen made of `linked`. `used` has a byte for
/// each of its functions: whether it ran in the instrumented copy.
pub fn split(linked: &[u8], app: &[u8], used: &[u8], limit: usize) -> Result<Split> {
    let uses = data::uses(linked)?;
    let from = Module::read(linked)?.segments()?;
    let app = Module::read(app)?;
    let plan = plan(&app, used, &uses, limit)?;
    same_data(&from, &app.segments()?, &plan)?;
    Writer::new(&app, &plan)?.write()
}

/// wasm-bindgen must not have moved the data that goes to the parts.
fn same_data(linked: &[(u32, &[u8])], app: &[(u32, &[u8])], plan: &Plan) -> Result<()> {
    for r in plan.parts.iter().flat_map(|p| &p.data) {
        if bytes_at(linked, r)? != bytes_at(app, r)? {
            return Err(format!(
                "the data at {:#x} is not that of the linked program",
                r.start
            )
            .into());
        }
    }
    Ok(())
}

fn bytes_at<'a>(segments: &[(u32, &'a [u8])], r: &Range<u32>) -> Result<&'a [u8]> {
    segments
        .iter()
        .find_map(|(start, bytes)| {
            let from = r.start.checked_sub(*start)? as usize;
            bytes.get(from..from + (r.end - r.start) as usize)
        })
        .ok_or_else(|| format!("no data at {:#x}", r.start).into())
}

struct Writer<'m, 'a> {
    app: &'m Module<'a>,
    plan: &'m Plan,
    /// The function that loads a part.
    load: u32,
    /// The place in the table of every function that is called from
    /// another module.
    slot: Vec<Option<u32>>,
    slots: Vec<u32>,
    /// The functions with a stub in the app.
    stubs: Vec<u32>,
    /// The number in the app of every function: itself or its stub.
    in_app: Vec<u32>,
    /// The type of `loadPart`, and those of the other functions.
    types: TypeSection,
}

const NONE: u32 = u32::MAX;

impl<'m, 'a> Writer<'m, 'a> {
    fn new(app: &'m Module<'a>, plan: &'m Plan) -> Result<Self> {
        let imported = app.imported_functions;
        let load = app
            .imports
            .iter()
            .filter(|i| matches!(i.ty, TypeRef::Func(_)))
            .position(|i| i.name.starts_with("__wbg_loadPart_"))
            .ok_or("the app does not import loadPart")? as u32;
        let ty = app.type_of(load);
        if ty.params() != [wasmparser::ValType::I32] || !ty.results().is_empty() {
            return Err("loadPart is not a function of one number".into());
        }

        let part = |f: u32| {
            (f as usize)
                .checked_sub(imported)
                .and_then(|i| plan.functions[i])
        };
        let mut outside = vec![false; app.functions.len()];
        let mut stubbed = vec![false; app.functions.len()];
        for (i, body) in app.bodies.iter().enumerate() {
            let here = plan.functions[i];
            for op in body.get_operators_reader()? {
                if let Operator::Call { function_index: f } = op? {
                    if part(f) != here {
                        outside[f as usize] |= here.is_some() || part(f).is_some();
                        stubbed[f as usize] |= part(f).is_some();
                    }
                }
            }
        }
        let mut address_taken = |f: u32| {
            if part(f).is_some() {
                outside[f as usize] = true;
                stubbed[f as usize] = true;
            }
        };
        for e in &app.exports {
            if e.kind == wasmparser::ExternalKind::Func {
                address_taken(e.index);
            }
        }
        for e in &app.elements {
            for f in element_functions(e)? {
                address_taken(f);
            }
        }
        for g in &app.globals {
            for op in g.init_expr.get_operators_reader() {
                if let Operator::RefFunc { function_index } = op? {
                    address_taken(function_index);
                }
            }
        }

        let slots: Vec<u32> = (0..outside.len() as u32)
            .filter(|f| outside[*f as usize])
            .collect();
        let mut slot = vec![None; outside.len()];
        for (at, f) in slots.iter().enumerate() {
            slot[*f as usize] = Some(at as u32);
        }
        let stubs: Vec<u32> = (0..stubbed.len() as u32)
            .filter(|f| stubbed[*f as usize])
            .collect();
        let mut in_app = vec![NONE; outside.len()];
        let mut next = 0;
        for f in 0..outside.len() as u32 {
            if part(f).is_none() {
                in_app[f as usize] = next;
                next += 1;
            }
        }
        for f in &stubs {
            in_app[*f as usize] = next;
            next += 1;
        }
        let mut types = TypeSection::new();
        for ty in &app.types {
            types.ty().func_type(&App(&[]).func_type(ty.clone())?);
        }
        Ok(Writer {
            app,
            plan,
            load,
            slot,
            slots,
            stubs,
            in_app,
            types,
        })
    }

    fn write(self) -> Result<Split> {
        let parts: Vec<Part> = (0..self.plan.parts.len())
            .map(|p| {
                Ok(Part {
                    wasm: self.part(p)?,
                    about: self.plan.parts[p].about.clone(),
                })
            })
            .collect::<Result<_>>()?;
        let mut hash = Sha256::new();
        hash.update(self.main("")?);
        for part in &parts {
            hash.update(&part.wasm);
        }
        let id: String = hash
            .finalize()
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Split {
            app: self.main(&id)?,
            parts,
            kept: self.plan.kept.clone(),
            id,
        })
    }

    /// The app itself. Its exports `nex:...` are what the parts import, and
    /// `nex:id:<id>` tells parts.js which parts are its own.
    fn main(&self, id: &str) -> Result<Vec<u8>> {
        let app = self.app;
        let mut to = App(&self.in_app);
        let parts = self.plan.parts.len() as u32;

        let mut imports = ImportSection::new();
        for i in &app.imports {
            to.parse_import(&mut imports, *i)?;
        }
        let mut functions = FunctionSection::new();
        for (i, part) in self.plan.functions.iter().enumerate() {
            if part.is_none() {
                functions.function(app.functions[app.imported_functions + i]);
            }
        }
        for f in &self.stubs {
            functions.function(app.functions[*f as usize]);
        }

        let mut tables = TableSection::new();
        for t in &app.tables {
            to.parse_table(&mut tables, t.clone())?;
        }
        tables.table(self.table());
        let mut memories = MemorySection::new();
        memories.memory(to.memory_type(app.memories[0])?);

        let mut globals = GlobalSection::new();
        for g in &app.globals {
            to.parse_global(&mut globals, g.clone())?;
        }
        let first_flag = (app.imported_globals + app.globals.len()) as u32;
        let flag = GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        };
        for _ in 0..parts {
            globals.global(flag, &ConstExpr::i32_const(0));
        }

        let mut exports = ExportSection::new();
        for e in &app.exports {
            to.parse_export(&mut exports, *e)?;
        }
        exports.export("nex:memory", ExportKind::Memory, 0);
        for t in 0..=app.tables.len() as u32 {
            exports.export(&format!("nex:table{t}"), ExportKind::Table, t);
        }
        for g in 0..first_flag {
            exports.export(&format!("nex:global{g}"), ExportKind::Global, g);
        }
        for p in 0..parts {
            exports.export(&format!("nex:part{p}"), ExportKind::Global, first_flag + p);
        }
        exports.export(&format!("nex:id:{id}"), ExportKind::Memory, 0);

        let mut elements = ElementSection::new();
        for e in &app.elements {
            to.parse_element(&mut elements, e.clone())?;
        }
        let places: Vec<u32> = self
            .slots
            .iter()
            .map(|f| self.in_app[*f as usize])
            .collect();
        let table = app.tables.len() as u32;
        elements.active(
            Some(table),
            &ConstExpr::i32_const(0),
            Elements::Functions(places.into()),
        );

        let mut code = CodeSection::new();
        for (i, body) in app.bodies.iter().enumerate() {
            if self.plan.functions[i].is_none() {
                to.parse_function_body(&mut code, body.clone())?;
            }
        }
        for f in &self.stubs {
            let part = self.part_of(*f).expect("a stub is of a function in a part") as u32;
            let mut stub = Function::new([]);
            stub.instruction(&Instruction::GlobalGet(first_flag + part));
            stub.instruction(&Instruction::I32Eqz);
            stub.instruction(&Instruction::If(BlockType::Empty));
            stub.instruction(&Instruction::I32Const(part as i32));
            stub.instruction(&Instruction::Call(self.load));
            stub.instruction(&Instruction::End);
            for p in 0..app.type_of(*f).params().len() as u32 {
                stub.instruction(&Instruction::LocalGet(p));
            }
            self.call(&mut stub, *f)?;
            stub.instruction(&Instruction::End);
            code.function(&stub);
        }

        let mut moved: Vec<&Range<u32>> = self.plan.parts.iter().flat_map(|p| &p.data).collect();
        moved.sort_by_key(|r| r.start);
        let mut data = DataSection::new();
        for (start, bytes) in app.segments()? {
            let end = start + bytes.len() as u32;
            let mut at = start;
            let mut keep = |from: u32, to: u32| {
                if from < to {
                    let kept = &bytes[(from - start) as usize..(to - start) as usize];
                    data.active(0, &ConstExpr::i32_const(from as i32), kept.iter().copied());
                }
            };
            for r in moved.iter().filter(|r| r.start >= start && r.end <= end) {
                keep(at, r.start);
                at = r.end;
            }
            keep(at, end);
        }

        let mut out = wasm_encoder::Module::new();
        out.section(&self.types)
            .section(&imports)
            .section(&functions)
            .section(&tables);
        out.section(&memories).section(&globals).section(&exports);
        if let Some(f) = app.start {
            out.section(&wasm_encoder::StartSection {
                function_index: self.in_app[f as usize],
            });
        }
        out.section(&elements).section(&code).section(&data);
        self.name(&mut out, &self.in_app);
        checked(out)
    }

    /// The part `p`: it imports the app's memory, tables and globals.
    fn part(&self, p: usize) -> Result<Vec<u8>> {
        let app = self.app;
        let mine: Vec<u32> = (0..self.plan.functions.len())
            .filter(|i| self.plan.functions[*i] == Some(p))
            .map(|i| (app.imported_functions + i) as u32)
            .collect();
        let mut here = vec![NONE; app.functions.len()];
        for (i, f) in mine.iter().enumerate() {
            here[*f as usize] = i as u32;
        }

        let mut to = App(&here);
        let mut imports = ImportSection::new();
        let memory = to.memory_type(app.memories[0])?;
        imports.import("nex", "nex:memory", EntityType::Memory(memory));
        for (t, table) in app.tables.iter().enumerate() {
            let mut ty = to.table_type(table.ty)?;
            // (the app's own code may have made it larger)
            ty.maximum = table.ty.maximum;
            imports.import("nex", &format!("nex:table{t}"), EntityType::Table(ty));
        }
        let table = app.tables.len() as u32;
        imports.import(
            "nex",
            &format!("nex:table{table}"),
            EntityType::Table(self.table()),
        );
        let imported = app.imports.iter().filter_map(|i| match i.ty {
            TypeRef::Global(ty) => Some(ty),
            _ => None,
        });
        for (g, ty) in imported.chain(app.globals.iter().map(|g| g.ty)).enumerate() {
            let ty = to.global_type(ty)?;
            imports.import("nex", &format!("nex:global{g}"), EntityType::Global(ty));
        }

        let mut functions = FunctionSection::new();
        let mut elements = ElementSection::new();
        let mut code = CodeSection::new();
        for (i, f) in mine.iter().enumerate() {
            functions.function(app.functions[*f as usize]);
            if let Some(slot) = self.slot[*f as usize] {
                elements.active(
                    Some(table),
                    &ConstExpr::i32_const(slot as i32),
                    Elements::Functions(Cow::Owned(vec![i as u32])),
                );
            }
            let body = &app.bodies[*f as usize - app.imported_functions];
            let mut function = to.new_function_with_parsed_locals(body)?;
            let mut reader = body.get_operators_reader()?;
            while !reader.eof() {
                match to.parse_instruction(&mut reader)? {
                    Instruction::Call(f) if f & OUTSIDE != 0 => {
                        self.call(&mut function, f & !OUTSIDE)?
                    }
                    other => {
                        function.instruction(&other);
                    }
                }
            }
            code.function(&function);
        }
        let segments = app.segments()?;
        let mut data = DataSection::new();
        for r in &self.plan.parts[p].data {
            let bytes = bytes_at(&segments, r)?;
            data.active(
                0,
                &ConstExpr::i32_const(r.start as i32),
                bytes.iter().copied(),
            );
        }

        let mut out = wasm_encoder::Module::new();
        out.section(&self.types)
            .section(&imports)
            .section(&functions);
        out.section(&elements).section(&code).section(&data);
        self.name(&mut out, &here);
        checked(out)
    }

    /// The names of the functions, to read call stacks: only when
    /// NEX_SPLIT_NAMES is set, as they take about a tenth of the download.
    fn name(&self, out: &mut wasm_encoder::Module, numbers: &[u32]) {
        if std::env::var_os("NEX_SPLIT_NAMES").is_none() {
            return;
        }
        let mut named: Vec<(u32, &str)> = numbers
            .iter()
            .enumerate()
            .filter(|(_, n)| **n != NONE)
            .filter_map(|(f, n)| Some((*n, *self.app.names.get(&(f as u32))?)))
            .collect();
        named.sort_unstable();
        let mut functions = NameMap::new();
        for (n, name) in named {
            functions.append(n, name);
        }
        let mut names = NameSection::new();
        names.functions(&functions);
        out.section(&names);
    }

    fn part_of(&self, f: u32) -> Option<usize> {
        (f as usize)
            .checked_sub(self.app.imported_functions)
            .and_then(|i| self.plan.functions[i])
    }

    /// The table through which the modules call each other.
    fn table(&self) -> TableType {
        let size = self.slots.len() as u64;
        TableType {
            element_type: RefType::FUNCREF,
            table64: false,
            minimum: size,
            maximum: Some(size),
            shared: false,
        }
    }

    /// Calls the function `f` of another module.
    fn call(&self, code: &mut Function, f: u32) -> Result<()> {
        let slot = self.slot[f as usize].ok_or("a function without a place in the table")?;
        code.instruction(&Instruction::I32Const(slot as i32));
        code.instruction(&Instruction::CallIndirect {
            type_index: self.app.functions[f as usize],
            table_index: self.app.tables.len() as u32,
        });
        Ok(())
    }
}

/// The bytes of a module that a browser will take.
fn checked(module: wasm_encoder::Module) -> Result<Vec<u8>> {
    let wasm = module.finish();
    wasmparser::Validator::new().validate_all(&wasm)?;
    Ok(wasm)
}

fn element_functions(e: &wasmparser::Element) -> Result<Vec<u32>> {
    if !matches!(e.kind, ElementKind::Active { .. }) {
        return Err("a table that is not filled at the start".into());
    }
    let mut functions = Vec::new();
    match &e.items {
        ElementItems::Functions(r) => {
            for f in r.clone() {
                functions.push(f?);
            }
        }
        ElementItems::Expressions(_, r) => {
            for expr in r.clone() {
                for op in expr?.get_operators_reader() {
                    if let Operator::RefFunc { function_index } = op? {
                        functions.push(function_index);
                    }
                }
            }
        }
    }
    Ok(functions)
}

/// Marks a function that the module being written does not have.
const OUTSIDE: u32 = 1 << 31;

/// Writes code with the functions numbered as in the list.
struct App<'n>(&'n [u32]);

impl Reencode for App<'_> {
    type Error = std::convert::Infallible;

    fn function_index(&mut self, f: u32) -> std::result::Result<u32, Error<Self::Error>> {
        Ok(match self.0.get(f as usize) {
            Some(&NONE) => f | OUTSIDE,
            Some(&n) => n,
            None => utils::function_index(self, f),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Piece, Uses};

    /// `start` calls `far`, which calls `near` and `helper`; `helper` is
    /// only called from there. `table` is only read by `far`, `text` by both.
    const APP: &str = r#"(module
        (type $n (func (param i32) (result i32)))
        (import "js" "__wbg_loadPart_1" (func $load (param i32)))
        (memory 1)
        (table 1 funcref)
        (global $sp (mut i32) (i32.const 1000))
        (func $start (export "start") (type $n)
            (drop (i32.load (i32.const 2100))) (call $far (local.get 0)))
        (func $near (export "near") (type $n)
            (i32.add (local.get 0) (i32.load (i32.const 2100))))
        (func $far (type $n) (local $x i64)
            (global.set $sp (i32.const 5))
            (i32.add (i32.load (i32.const 2000))
                (call $near (call $helper (call_indirect (type $n) (local.get 0) (i32.const 0))))))
        (func $helper (type $n) (drop (i32.load (i32.const 2100)))
            (drop (i32.load (i32.const 2000))) (i32.mul (local.get 0) (i32.const 3)))
        (elem (i32.const 0) $far)
        (data (i32.const 2000) "%TABLE%%TEXT%"))"#;

    fn app() -> Vec<u8> {
        let app = APP
            .replace("%TABLE%", &"t".repeat(100))
            .replace("%TEXT%", &"x".repeat(100));
        wat::parse_str(app).unwrap()
    }

    fn uses() -> Uses {
        let piece = |at| Piece {
            at,
            constant: true,
            name: String::new(),
        };
        Uses {
            pieces: vec![piece(2000..2100), piece(2100..2200)],
            functions: [
                ("start".to_string(), vec![1]),
                ("near".to_string(), vec![1]),
                ("far".to_string(), vec![0]),
                ("helper".to_string(), vec![0, 1]),
            ]
            .into(),
            pointers: vec![vec![]; 2],
            unknown: vec![],
        }
    }

    fn split_app(uses: &Uses) -> Split {
        let bytes = app();
        let app = Module::read(&bytes).unwrap();
        let plan = plan(&app, &[1, 1, 0, 0], uses, 1 << 20).unwrap();
        Writer::new(&app, &plan).unwrap().write().unwrap()
    }

    fn data_of(wasm: &[u8]) -> Vec<(u32, usize)> {
        let segments = Module::read_part(wasm).unwrap().segments().unwrap();
        segments
            .into_iter()
            .map(|(at, bytes)| (at, bytes.len()))
            .collect()
    }

    #[test]
    fn moves_what_the_start_does_not_need() {
        let split = split_app(&uses());
        let app = Module::read(&split.app).unwrap();
        // start, near and the stub of far; helper needs none
        assert_eq!(app.bodies.len(), 3);
        assert_eq!(data_of(&split.app), [(2100, 100)]);
        // the shared data (none here), and far with helper and the table
        assert_eq!(split.parts.len(), 2);
        assert_eq!(data_of(&split.parts[0].wasm), []);
        assert_eq!(
            Module::read_part(&split.parts[1].wasm)
                .unwrap()
                .bodies
                .len(),
            2
        );
        assert_eq!(data_of(&split.parts[1].wasm), [(2000, 100)]);
        let id = format!("nex:id:{}", split.id);
        assert!(app.exports.iter().any(|e| e.name == id));
    }

    #[test]
    fn keeps_data_that_may_be_needed() {
        // reached from the start through other data
        let mut through = uses();
        through.pointers[1] = vec![0];
        assert_eq!(data_of(&split_app(&through).app), [(2000, 200)]);
        // may be written to
        let mut changing = uses();
        changing.pieces[0].constant = false;
        assert_eq!(data_of(&split_app(&changing).app), [(2000, 200)]);
        // used by a function that the app has under another name
        let mut renamed = uses();
        renamed.functions.insert("gone".into(), vec![0]);
        assert_eq!(data_of(&split_app(&renamed).app), [(2000, 200)]);
        // used in a way that is not known
        let mut unknown = uses();
        unknown.unknown = vec![0];
        assert_eq!(data_of(&split_app(&unknown).app), [(2000, 200)]);
    }

    #[test]
    fn notes_what_runs() {
        let noting = crate::instrument::instrument(&app()).unwrap();
        wasmparser::Validator::new().validate_all(&noting).unwrap();
    }
}
