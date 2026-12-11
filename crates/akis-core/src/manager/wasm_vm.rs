//! Yakıt sayaçlı (fuel-metered) ve bellek sınırlı saf-Rust WebAssembly MVP bayt kodu yürütücüsü (§13 #29).
//!
//! Harici JIT bağımlılığı olmadan gerçek `.wasm` (Core v1) eklenti modüllerini deterministik ve
//! güvenli biçimde çalıştırır:
//! - Her yönerge yakıt tüketir (`OutOfFuel` — sonsuz döngü imkânsız)
//! - Doğrusal bellek en çok 4 MiB (64 × 64 KiB sayfa) ile sınırlıdır ve her yükleme/yazma sınır denetimlidir
//! - Çağrı derinliği en çok 64 çerçeveyle sınırlıdır (`CallStackExhausted`)
//! - Host içe aktarımları (`env.akis_log`, `env.akis_http_check`) eklenti manifestinin
//!   `PluginCapability` + SSRF korumasıyla denetlenir.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::plugins::{PluginManifest, enforce_http_capability};

pub const DEFAULT_WASM_FUEL: u64 = 100_000;
pub const WASM_PAGE_SIZE: usize = 65_536;
pub const MAX_WASM_PAGES: usize = 64; // 4 MiB üst sınır
const MAX_CALL_DEPTH: usize = 64;
const MAX_STACK_VALUES: usize = 4_096;
const MAX_LOG_ENTRY_BYTES: usize = 512;
const MAX_LOG_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WasmTrap {
    InvalidModule(String),
    ExportNotFound(String),
    OutOfFuel,
    CallStackExhausted,
    MemoryOutOfBounds,
    DivisionByZero,
    Unreachable,
    CapabilityDenied(String),
    StackUnderflow,
    UnsupportedOpcode(u8),
}

impl std::fmt::Display for WasmTrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidModule(s) => write!(f, "Geçersiz WASM modülü: {s}"),
            Self::ExportNotFound(s) => write!(f, "WASM dışa aktarımı bulunamadı: `{s}`"),
            Self::OutOfFuel => write!(
                f,
                "WASM eklentisi yakıt sınırını aştı (sonsuz döngü koruması)."
            ),
            Self::CallStackExhausted => write!(f, "WASM çağrı yığını taşması."),
            Self::MemoryOutOfBounds => write!(f, "WASM doğrusal bellek sınır dışı erişimi."),
            Self::DivisionByZero => write!(f, "WASM sıfıra bölme hatası."),
            Self::Unreachable => write!(f, "WASM unreachable tuzağı."),
            Self::CapabilityDenied(s) => write!(f, "WASM yetenek reddi: {s}"),
            Self::StackUnderflow => write!(f, "WASM değer yığını boş."),
            Self::UnsupportedOpcode(op) => write!(f, "Desteklenmeyen WASM işlem kodu: 0x{op:02x}"),
        }
    }
}

impl std::error::Error for WasmTrap {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValType {
    I32,
    I64,
}

#[derive(Debug, Clone)]
struct FuncSig {
    params: Vec<ValType>,
    results: Vec<ValType>,
}

#[derive(Debug, Clone)]
struct HostImport {
    module: String,
    name: String,
    type_idx: usize,
}

#[derive(Debug, Clone)]
struct FuncBody {
    locals: Vec<ValType>,
    code: Vec<u8>,
}

#[derive(Debug, Clone)]
struct DataSeg {
    offset: usize,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
struct ParsedModule {
    types: Vec<FuncSig>,
    imports: Vec<HostImport>,
    func_types: Vec<usize>,
    bodies: Vec<FuncBody>,
    exports: HashMap<String, usize>,
    initial_pages: usize,
    max_pages: usize,
    data_segments: Vec<DataSeg>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmExecResult {
    pub values: Vec<i64>,
    pub fuel_consumed: u64,
    pub logs: Vec<String>,
    pub memory_pages: usize,
}

fn read_uleb(data: &[u8], pos: &mut usize) -> Result<u32, WasmTrap> {
    let mut res = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let &b = data
            .get(*pos)
            .ok_or_else(|| WasmTrap::InvalidModule("LEB128 beklenmedik son".into()))?;
        *pos += 1;
        res |= u32::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok(res);
        }
        shift += 7;
    }
    Err(WasmTrap::InvalidModule("LEB128 u32 taşması".into()))
}

fn read_sleb_i32(data: &[u8], pos: &mut usize) -> Result<i32, WasmTrap> {
    let mut res = 0i64;
    let mut shift = 0u32;
    for _ in 0..5 {
        let &b = data
            .get(*pos)
            .ok_or_else(|| WasmTrap::InvalidModule("sLEB128 i32 beklenmedik son".into()))?;
        *pos += 1;
        res |= i64::from(b & 0x7F) << shift;
        shift += 7;
        if (b & 0x80) == 0 {
            if shift < 64 && (b & 0x40) != 0 {
                res |= !0i64 << shift;
            }
            return Ok(res as i32);
        }
    }
    Err(WasmTrap::InvalidModule("sLEB128 i32 taşması".into()))
}

fn read_sleb_i64(data: &[u8], pos: &mut usize) -> Result<i64, WasmTrap> {
    let mut res = 0i64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let &b = data
            .get(*pos)
            .ok_or_else(|| WasmTrap::InvalidModule("sLEB128 i64 beklenmedik son".into()))?;
        *pos += 1;
        res |= i64::from(b & 0x7F) << shift;
        shift += 7;
        if (b & 0x80) == 0 {
            if shift < 64 && (b & 0x40) != 0 {
                res |= !0i64 << shift;
            }
            return Ok(res);
        }
    }
    Err(WasmTrap::InvalidModule("sLEB128 i64 taşması".into()))
}

fn read_valtype(b: u8) -> Result<ValType, WasmTrap> {
    match b {
        0x7f => Ok(ValType::I32),
        0x7e => Ok(ValType::I64),
        other => Err(WasmTrap::InvalidModule(format!(
            "desteklenmeyen değer türü: 0x{other:02x}"
        ))),
    }
}

fn read_utf8<'a>(data: &'a [u8], pos: &mut usize, end: usize) -> Result<&'a str, WasmTrap> {
    let len = read_uleb(data, pos)? as usize;
    if *pos + len > end {
        return Err(WasmTrap::InvalidModule(
            "UTF-8 alanı bölüm sonunu aşıyor".into(),
        ));
    }
    let s = std::str::from_utf8(&data[*pos..*pos + len])
        .map_err(|_| WasmTrap::InvalidModule("geçersiz UTF-8 dizesi".into()))?;
    *pos += len;
    Ok(s)
}

fn parse_module(bytes: &[u8]) -> Result<ParsedModule, WasmTrap> {
    if bytes.len() < 8 || &bytes[..4] != b"\0asm" {
        return Err(WasmTrap::InvalidModule("WASM başlığı eksik".into()));
    }
    let ver = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if ver != 1 {
        return Err(WasmTrap::InvalidModule(format!(
            "sanal makine yalnızca Core v1 modüllerini çalıştırır (bulunan: 0x{ver:08x})"
        )));
    }

    let mut types = Vec::new();
    let mut imports = Vec::new();
    let mut func_types = Vec::new();
    let mut bodies = Vec::new();
    let mut exports = HashMap::new();
    let mut initial_pages = 1usize;
    let mut max_pages = MAX_WASM_PAGES;
    let mut data_segments = Vec::new();

    let mut pos = 8usize;
    while pos < bytes.len() {
        let sec_id = bytes[pos];
        pos += 1;
        let sec_len = read_uleb(bytes, &mut pos)? as usize;
        if pos + sec_len > bytes.len() {
            return Err(WasmTrap::InvalidModule("bölüm uzunluğu taşması".into()));
        }
        let sec_end = pos + sec_len;
        let mut cur = pos;

        match sec_id {
            // Section 1: Type
            1 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let form = *bytes
                        .get(cur)
                        .ok_or_else(|| WasmTrap::InvalidModule("tür tanımı kesik".into()))?;
                    cur += 1;
                    if form != 0x60 {
                        return Err(WasmTrap::InvalidModule("beklenmeyen tür biçimi".into()));
                    }
                    let pc = read_uleb(bytes, &mut cur)? as usize;
                    let mut params = Vec::with_capacity(pc);
                    for _ in 0..pc {
                        params.push(read_valtype(bytes[cur])?);
                        cur += 1;
                    }
                    let rc = read_uleb(bytes, &mut cur)? as usize;
                    let mut results = Vec::with_capacity(rc);
                    for _ in 0..rc {
                        results.push(read_valtype(bytes[cur])?);
                        cur += 1;
                    }
                    types.push(FuncSig { params, results });
                }
            }
            // Section 2: Import (yalnızca izinli host işlevleri)
            2 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let module = read_utf8(bytes, &mut cur, sec_end)?.to_string();
                    let name = read_utf8(bytes, &mut cur, sec_end)?.to_string();
                    let kind = *bytes
                        .get(cur)
                        .ok_or_else(|| WasmTrap::InvalidModule("import türü kesik".into()))?;
                    cur += 1;
                    if kind != 0x00 {
                        return Err(WasmTrap::InvalidModule(
                            "yalnızca işlev import'ları desteklenir".into(),
                        ));
                    }
                    let type_idx = read_uleb(bytes, &mut cur)? as usize;
                    if type_idx >= types.len() {
                        return Err(WasmTrap::InvalidModule("geçersiz import tür dizini".into()));
                    }
                    if module != "env" || !matches!(name.as_str(), "akis_log" | "akis_http_check") {
                        return Err(WasmTrap::CapabilityDenied(format!(
                            "izin verilmeyen host işlevi: {module}.{name}"
                        )));
                    }
                    imports.push(HostImport {
                        module,
                        name,
                        type_idx,
                    });
                }
            }
            // Section 3: Function
            3 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let tidx = read_uleb(bytes, &mut cur)? as usize;
                    if tidx >= types.len() {
                        return Err(WasmTrap::InvalidModule("geçersiz işlev tür dizini".into()));
                    }
                    func_types.push(tidx);
                }
            }
            // Section 5: Memory
            5 => {
                let count = read_uleb(bytes, &mut cur)?;
                if count > 1 {
                    return Err(WasmTrap::InvalidModule(
                        "en çok 1 doğrusal bellek desteklenir".into(),
                    ));
                }
                if count == 1 {
                    let flags = bytes[cur];
                    cur += 1;
                    initial_pages = read_uleb(bytes, &mut cur)? as usize;
                    if flags & 1 != 0 {
                        max_pages = (read_uleb(bytes, &mut cur)? as usize).min(MAX_WASM_PAGES);
                    }
                    if initial_pages > MAX_WASM_PAGES || initial_pages > max_pages {
                        return Err(WasmTrap::InvalidModule(
                            "WASM başlangıç belleği 4 MiB sınırını aşıyor".into(),
                        ));
                    }
                }
            }
            // Section 7: Export
            7 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let name = read_utf8(bytes, &mut cur, sec_end)?.to_string();
                    let kind = *bytes
                        .get(cur)
                        .ok_or_else(|| WasmTrap::InvalidModule("export türü kesik".into()))?;
                    cur += 1;
                    let idx = read_uleb(bytes, &mut cur)? as usize;
                    if kind == 0x00 {
                        exports.insert(name, idx);
                    }
                }
            }
            // Section 10: Code
            10 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let body_len = read_uleb(bytes, &mut cur)? as usize;
                    if cur + body_len > sec_end {
                        return Err(WasmTrap::InvalidModule("kod gövdesi taşması".into()));
                    }
                    let body_end = cur + body_len;
                    let local_groups = read_uleb(bytes, &mut cur)?;
                    let mut locals = Vec::new();
                    for _ in 0..local_groups {
                        let n = read_uleb(bytes, &mut cur)? as usize;
                        let vt = read_valtype(bytes[cur])?;
                        cur += 1;
                        if locals.len() + n > 1024 {
                            return Err(WasmTrap::InvalidModule("çok fazla yerel değişken".into()));
                        }
                        for _ in 0..n {
                            locals.push(vt);
                        }
                    }
                    let code = bytes[cur..body_end].to_vec();
                    cur = body_end;
                    bodies.push(FuncBody { locals, code });
                }
            }
            // Section 11: Data (aktif segmentler)
            11 => {
                let count = read_uleb(bytes, &mut cur)?;
                for _ in 0..count {
                    let mode = read_uleb(bytes, &mut cur)?;
                    if mode != 0 {
                        return Err(WasmTrap::InvalidModule(
                            "yalnızca aktif veri segmenti desteklenir".into(),
                        ));
                    }
                    // offset expr: i32.const <off> end (0x41 ... 0x0b)
                    if bytes.get(cur) != Some(&0x41) {
                        return Err(WasmTrap::InvalidModule(
                            "veri segmenti i32.const ofseti bekleniyordu".into(),
                        ));
                    }
                    cur += 1;
                    let offset = read_sleb_i32(bytes, &mut cur)?;
                    if offset < 0 || bytes.get(cur) != Some(&0x0b) {
                        return Err(WasmTrap::InvalidModule(
                            "geçersiz veri segmenti ofseti".into(),
                        ));
                    }
                    cur += 1;
                    let dlen = read_uleb(bytes, &mut cur)? as usize;
                    if cur + dlen > sec_end {
                        return Err(WasmTrap::InvalidModule("veri segmenti taşması".into()));
                    }
                    data_segments.push(DataSeg {
                        offset: offset as usize,
                        bytes: bytes[cur..cur + dlen].to_vec(),
                    });
                    cur += dlen;
                }
            }
            _ => {}
        }

        pos = sec_end;
    }

    if func_types.len() != bodies.len() {
        return Err(WasmTrap::InvalidModule(
            "işlev sayısı ile kod gövdesi sayısı uyuşmuyor".into(),
        ));
    }

    Ok(ParsedModule {
        types,
        imports,
        func_types,
        bodies,
        exports,
        initial_pages,
        max_pages,
        data_segments,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtrlKind {
    Block,
    Loop,
    If,
}

#[derive(Debug, Clone, Copy)]
struct CtrlTarget {
    else_pc: Option<usize>,
    end_pc: usize,
}

/// İşlev gövdesindeki `block`/`loop`/`if`/`else`/`end` eşleşmelerini tek geçişte çıkarır.
fn build_jump_table(code: &[u8]) -> Result<HashMap<usize, CtrlTarget>, WasmTrap> {
    let mut table: HashMap<usize, CtrlTarget> = HashMap::new();
    let mut stack: Vec<(usize, CtrlKind, Option<usize>)> = Vec::new();
    let mut pc = 0usize;
    while pc < code.len() {
        let op = code[pc];
        let op_pc = pc;
        pc += 1;
        match op {
            0x02..=0x04 => {
                // blocktype: 0x40 (empty) veya valtype (0x7f / 0x7e)
                if pc >= code.len() {
                    return Err(WasmTrap::InvalidModule("eksik blocktype".into()));
                }
                pc += 1;
                let kind = match op {
                    0x02 => CtrlKind::Block,
                    0x03 => CtrlKind::Loop,
                    _ => CtrlKind::If,
                };
                stack.push((op_pc, kind, None));
            }
            0x05 => {
                let top = stack
                    .last_mut()
                    .ok_or_else(|| WasmTrap::InvalidModule("eşleşmeyen else".into()))?;
                if top.1 != CtrlKind::If || top.2.is_some() {
                    return Err(WasmTrap::InvalidModule("geçersiz else konumu".into()));
                }
                top.2 = Some(op_pc);
            }
            0x0b => {
                if let Some((start_pc, _kind, else_pc)) = stack.pop() {
                    table.insert(
                        start_pc,
                        CtrlTarget {
                            else_pc,
                            end_pc: op_pc,
                        },
                    );
                    if let Some(ep) = else_pc {
                        table.insert(
                            ep,
                            CtrlTarget {
                                else_pc: None,
                                end_pc: op_pc,
                            },
                        );
                    }
                }
            }
            0x0c | 0x0d | 0x10 | 0x20 | 0x21 | 0x22 | 0x3f | 0x40 => {
                let _ = read_uleb(code, &mut pc)?;
            }
            0x28 | 0x2c | 0x2d | 0x36 | 0x3a => {
                let _align = read_uleb(code, &mut pc)?;
                let _offset = read_uleb(code, &mut pc)?;
            }
            0x41 => {
                let _ = read_sleb_i32(code, &mut pc)?;
            }
            0x42 => {
                let _ = read_sleb_i64(code, &mut pc)?;
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(WasmTrap::InvalidModule("kapanmamış kontrol bloğu".into()));
    }
    Ok(table)
}

#[derive(Debug, Clone, Copy)]
struct CtrlFrame {
    kind: CtrlKind,
    start_pc: usize,
    end_pc: usize,
    stack_height: usize,
    arity: usize,
}

pub struct WasmSandbox<'a> {
    module: ParsedModule,
    manifest: &'a PluginManifest,
    memory: Vec<u8>,
    fuel_remaining: u64,
    fuel_budget: u64,
    logs: Vec<String>,
    call_depth: usize,
}

impl<'a> WasmSandbox<'a> {
    pub fn new(
        wasm_bytes: &[u8],
        manifest: &'a PluginManifest,
        max_fuel: u64,
    ) -> Result<Self, WasmTrap> {
        let module = parse_module(wasm_bytes)?;
        let mut memory = vec![0u8; module.initial_pages * WASM_PAGE_SIZE];
        for seg in &module.data_segments {
            let end = seg
                .offset
                .checked_add(seg.bytes.len())
                .ok_or(WasmTrap::MemoryOutOfBounds)?;
            if end > memory.len() {
                return Err(WasmTrap::MemoryOutOfBounds);
            }
            memory[seg.offset..end].copy_from_slice(&seg.bytes);
        }
        Ok(Self {
            module,
            manifest,
            memory,
            fuel_remaining: max_fuel,
            fuel_budget: max_fuel,
            logs: Vec::new(),
            call_depth: 0,
        })
    }

    pub fn write_memory(&mut self, offset: usize, data: &[u8]) -> Result<(), WasmTrap> {
        let end = offset
            .checked_add(data.len())
            .ok_or(WasmTrap::MemoryOutOfBounds)?;
        if end > self.memory.len() {
            return Err(WasmTrap::MemoryOutOfBounds);
        }
        self.memory[offset..end].copy_from_slice(data);
        Ok(())
    }

    pub fn read_memory(&self, offset: usize, len: usize) -> Result<&[u8], WasmTrap> {
        let end = offset.checked_add(len).ok_or(WasmTrap::MemoryOutOfBounds)?;
        if end > self.memory.len() {
            return Err(WasmTrap::MemoryOutOfBounds);
        }
        Ok(&self.memory[offset..end])
    }

    pub fn call_export(
        &mut self,
        export_name: &str,
        args: &[i64],
    ) -> Result<WasmExecResult, WasmTrap> {
        let &func_idx = self
            .module
            .exports
            .get(export_name)
            .ok_or_else(|| WasmTrap::ExportNotFound(export_name.to_string()))?;
        let values = self.call_func(func_idx, args)?;
        Ok(WasmExecResult {
            values,
            fuel_consumed: self.fuel_budget.saturating_sub(self.fuel_remaining),
            logs: self.logs.clone(),
            memory_pages: self.memory.len() / WASM_PAGE_SIZE,
        })
    }

    fn consume_fuel(&mut self) -> Result<(), WasmTrap> {
        if self.fuel_remaining == 0 {
            return Err(WasmTrap::OutOfFuel);
        }
        self.fuel_remaining -= 1;
        Ok(())
    }

    fn call_func(&mut self, func_idx: usize, args: &[i64]) -> Result<Vec<i64>, WasmTrap> {
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(WasmTrap::CallStackExhausted);
        }
        if func_idx < self.module.imports.len() {
            let imp = self.module.imports[func_idx].clone();
            return self.call_host(&imp, args);
        }
        let local_idx = func_idx - self.module.imports.len();
        let type_idx = *self
            .module
            .func_types
            .get(local_idx)
            .ok_or_else(|| WasmTrap::InvalidModule("geçersiz işlev dizini".into()))?;
        let sig = self.module.types[type_idx].clone();
        if args.len() != sig.params.len() {
            return Err(WasmTrap::InvalidModule("argüman sayısı uyuşmuyor".into()));
        }
        let body = self.module.bodies[local_idx].clone();
        let jumps = build_jump_table(&body.code)?;

        let mut locals = Vec::with_capacity(sig.params.len() + body.locals.len());
        locals.extend_from_slice(args);
        locals.resize(sig.params.len() + body.locals.len(), 0i64);

        self.call_depth += 1;
        let res = self.exec_body(&body.code, &jumps, &mut locals, sig.results.len());
        self.call_depth -= 1;
        res
    }

    fn call_host(&mut self, imp: &HostImport, args: &[i64]) -> Result<Vec<i64>, WasmTrap> {
        match (imp.module.as_str(), imp.name.as_str()) {
            ("env", "akis_log") => {
                if args.len() != 2 {
                    return Err(WasmTrap::InvalidModule(
                        "akis_log(ptr, len) 2 argüman ister".into(),
                    ));
                }
                let ptr =
                    usize::try_from(args[0] as i32).map_err(|_| WasmTrap::MemoryOutOfBounds)?;
                let len = (usize::try_from(args[1] as i32)
                    .map_err(|_| WasmTrap::MemoryOutOfBounds)?)
                .min(MAX_LOG_ENTRY_BYTES);
                let msg = String::from_utf8_lossy(self.read_memory(ptr, len)?).into_owned();
                if self.logs.len() < MAX_LOG_ENTRIES {
                    self.logs.push(msg);
                }
                Ok(Vec::new())
            }
            ("env", "akis_http_check") => {
                if args.len() != 2 {
                    return Err(WasmTrap::InvalidModule(
                        "akis_http_check(ptr, len) 2 argüman ister".into(),
                    ));
                }
                let ptr =
                    usize::try_from(args[0] as i32).map_err(|_| WasmTrap::MemoryOutOfBounds)?;
                let len =
                    usize::try_from(args[1] as i32).map_err(|_| WasmTrap::MemoryOutOfBounds)?;
                let url = std::str::from_utf8(self.read_memory(ptr, len)?)
                    .map_err(|_| WasmTrap::InvalidModule("HTTP URL geçersiz UTF-8".into()))?;
                enforce_http_capability(self.manifest, url).map_err(WasmTrap::CapabilityDenied)?;
                Ok(vec![1])
            }
            _ => Err(WasmTrap::CapabilityDenied(format!(
                "bilinmeyen host işlevi: {}.{}",
                imp.module, imp.name
            ))),
        }
    }

    fn exec_body(
        &mut self,
        code: &[u8],
        jumps: &HashMap<usize, CtrlTarget>,
        locals: &mut [i64],
        result_arity: usize,
    ) -> Result<Vec<i64>, WasmTrap> {
        let mut stack: Vec<i64> = Vec::with_capacity(64);
        let mut frames: Vec<CtrlFrame> = Vec::new();
        let mut pc = 0usize;

        let pop = |st: &mut Vec<i64>| st.pop().ok_or(WasmTrap::StackUnderflow);
        let push = |st: &mut Vec<i64>, v: i64| -> Result<(), WasmTrap> {
            if st.len() >= MAX_STACK_VALUES {
                return Err(WasmTrap::CallStackExhausted);
            }
            st.push(v);
            Ok(())
        };

        while pc < code.len() {
            self.consume_fuel()?;
            let op_pc = pc;
            let op = code[pc];
            pc += 1;

            match op {
                0x00 => return Err(WasmTrap::Unreachable),
                0x01 => {} // nop
                0x02..=0x04 => {
                    let bt = *code
                        .get(pc)
                        .ok_or_else(|| WasmTrap::InvalidModule("eksik blocktype".into()))?;
                    pc += 1;
                    let arity = usize::from(bt != 0x40);
                    let target = *jumps
                        .get(&op_pc)
                        .ok_or_else(|| WasmTrap::InvalidModule("eksik blok hedefi".into()))?;
                    let kind = match op {
                        0x02 => CtrlKind::Block,
                        0x03 => CtrlKind::Loop,
                        _ => CtrlKind::If,
                    };
                    if kind == CtrlKind::If {
                        let cond = pop(&mut stack)? as i32;
                        if cond == 0 {
                            if let Some(else_pc) = target.else_pc {
                                frames.push(CtrlFrame {
                                    kind,
                                    start_pc: pc,
                                    end_pc: target.end_pc,
                                    stack_height: stack.len(),
                                    arity,
                                });
                                pc = else_pc + 1;
                            } else {
                                pc = target.end_pc + 1;
                            }
                            continue;
                        }
                    }
                    frames.push(CtrlFrame {
                        kind,
                        start_pc: pc,
                        end_pc: target.end_pc,
                        stack_height: stack.len(),
                        arity,
                    });
                }
                0x05 => {
                    // `if` doğru dalının sonu: `end`'in sonrasına atla ve çerçeveyi kapat.
                    let target = *jumps
                        .get(&op_pc)
                        .ok_or_else(|| WasmTrap::InvalidModule("eksik else hedefi".into()))?;
                    frames.pop();
                    pc = target.end_pc + 1;
                }
                0x0b => {
                    if frames.pop().is_none() {
                        break;
                    }
                }
                0x0c | 0x0d => {
                    let depth = read_uleb(code, &mut pc)? as usize;
                    let take = if op == 0x0d {
                        (pop(&mut stack)? as i32) != 0
                    } else {
                        true
                    };
                    if !take {
                        continue;
                    }
                    if depth == frames.len() {
                        break; // işlevden dönüş
                    }
                    if depth > frames.len() {
                        return Err(WasmTrap::InvalidModule("br derinliği aşıldı".into()));
                    }
                    let target_idx = frames.len() - 1 - depth;
                    let frame = frames[target_idx];
                    if frame.kind == CtrlKind::Loop {
                        frames.truncate(target_idx + 1);
                        stack.truncate(frame.stack_height);
                        pc = frame.start_pc;
                    } else {
                        let mut kept = Vec::with_capacity(frame.arity);
                        for _ in 0..frame.arity {
                            kept.push(pop(&mut stack)?);
                        }
                        kept.reverse();
                        frames.truncate(target_idx);
                        stack.truncate(frame.stack_height);
                        for v in kept {
                            push(&mut stack, v)?;
                        }
                        pc = frame.end_pc + 1;
                    }
                }
                0x0f => break, // return
                0x10 => {
                    let callee = read_uleb(code, &mut pc)? as usize;
                    let sig_idx = if callee < self.module.imports.len() {
                        self.module.imports[callee].type_idx
                    } else {
                        *self
                            .module
                            .func_types
                            .get(callee - self.module.imports.len())
                            .ok_or_else(|| WasmTrap::InvalidModule("geçersiz call dizini".into()))?
                    };
                    let n_params = self.module.types[sig_idx].params.len();
                    let mut cargs = Vec::with_capacity(n_params);
                    for _ in 0..n_params {
                        cargs.push(pop(&mut stack)?);
                    }
                    cargs.reverse();
                    let rets = self.call_func(callee, &cargs)?;
                    for v in rets {
                        push(&mut stack, v)?;
                    }
                }
                0x1a => {
                    let _ = pop(&mut stack)?;
                }
                0x1b => {
                    let c = pop(&mut stack)? as i32;
                    let v2 = pop(&mut stack)?;
                    let v1 = pop(&mut stack)?;
                    push(&mut stack, if c != 0 { v1 } else { v2 })?;
                }
                0x20 => {
                    let idx = read_uleb(code, &mut pc)? as usize;
                    let v = *locals
                        .get(idx)
                        .ok_or_else(|| WasmTrap::InvalidModule("local.get sınır dışı".into()))?;
                    push(&mut stack, v)?;
                }
                0x21 => {
                    let idx = read_uleb(code, &mut pc)? as usize;
                    let v = pop(&mut stack)?;
                    let slot = locals
                        .get_mut(idx)
                        .ok_or_else(|| WasmTrap::InvalidModule("local.set sınır dışı".into()))?;
                    *slot = v;
                }
                0x22 => {
                    let idx = read_uleb(code, &mut pc)? as usize;
                    let v = *stack.last().ok_or(WasmTrap::StackUnderflow)?;
                    let slot = locals
                        .get_mut(idx)
                        .ok_or_else(|| WasmTrap::InvalidModule("local.tee sınır dışı".into()))?;
                    *slot = v;
                }
                // i32.load / i32.load8_s / i32.load8_u
                0x28 | 0x2c | 0x2d => {
                    let _align = read_uleb(code, &mut pc)?;
                    let offset = read_uleb(code, &mut pc)? as usize;
                    let base = pop(&mut stack)? as u32 as usize;
                    let addr = base
                        .checked_add(offset)
                        .ok_or(WasmTrap::MemoryOutOfBounds)?;
                    let val: i64 = match op {
                        0x28 => {
                            let s = self.read_memory(addr, 4)?;
                            i64::from(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
                        }
                        0x2c => i64::from(self.read_memory(addr, 1)?[0] as i8),
                        _ => i64::from(self.read_memory(addr, 1)?[0]),
                    };
                    push(&mut stack, val)?;
                }
                // i32.store / i32.store8
                0x36 | 0x3a => {
                    let _align = read_uleb(code, &mut pc)?;
                    let offset = read_uleb(code, &mut pc)? as usize;
                    let val = pop(&mut stack)? as i32;
                    let base = pop(&mut stack)? as u32 as usize;
                    let addr = base
                        .checked_add(offset)
                        .ok_or(WasmTrap::MemoryOutOfBounds)?;
                    if op == 0x36 {
                        self.write_memory(addr, &val.to_le_bytes())?;
                    } else {
                        self.write_memory(addr, &[val as u8])?;
                    }
                }
                // memory.size
                0x3f => {
                    let _ = read_uleb(code, &mut pc)?;
                    push(&mut stack, (self.memory.len() / WASM_PAGE_SIZE) as i64)?;
                }
                // memory.grow
                0x40 => {
                    let _ = read_uleb(code, &mut pc)?;
                    let delta = pop(&mut stack)? as u32 as usize;
                    let cur_pages = self.memory.len() / WASM_PAGE_SIZE;
                    let next_pages = cur_pages.saturating_add(delta);
                    if next_pages > self.module.max_pages {
                        push(&mut stack, -1)?;
                    } else {
                        self.memory.resize(next_pages * WASM_PAGE_SIZE, 0);
                        push(&mut stack, cur_pages as i64)?;
                    }
                }
                0x41 => {
                    let v = read_sleb_i32(code, &mut pc)?;
                    push(&mut stack, i64::from(v))?;
                }
                0x42 => {
                    let v = read_sleb_i64(code, &mut pc)?;
                    push(&mut stack, v)?;
                }
                0x45 => {
                    let a = pop(&mut stack)? as i32;
                    push(&mut stack, i64::from(i32::from(a == 0)))?;
                }
                0x46..=0x4f => {
                    let b = pop(&mut stack)? as i32;
                    let a = pop(&mut stack)? as i32;
                    let cond = match op {
                        0x46 => a == b,
                        0x47 => a != b,
                        0x48 => a < b,
                        0x49 => (a as u32) < (b as u32),
                        0x4a => a > b,
                        0x4b => (a as u32) > (b as u32),
                        0x4c => a <= b,
                        0x4d => (a as u32) <= (b as u32),
                        0x4e => a >= b,
                        _ => (a as u32) >= (b as u32),
                    };
                    push(&mut stack, i64::from(i32::from(cond)))?;
                }
                0x6a..=0x76 => {
                    let b = pop(&mut stack)? as i32;
                    let a = pop(&mut stack)? as i32;
                    let r = match op {
                        0x6a => a.wrapping_add(b),
                        0x6b => a.wrapping_sub(b),
                        0x6c => a.wrapping_mul(b),
                        0x6d => {
                            if b == 0 {
                                return Err(WasmTrap::DivisionByZero);
                            }
                            a.wrapping_div(b)
                        }
                        0x6e => {
                            if b == 0 {
                                return Err(WasmTrap::DivisionByZero);
                            }
                            ((a as u32) / (b as u32)) as i32
                        }
                        0x6f => {
                            if b == 0 {
                                return Err(WasmTrap::DivisionByZero);
                            }
                            a.wrapping_rem(b)
                        }
                        0x70 => {
                            if b == 0 {
                                return Err(WasmTrap::DivisionByZero);
                            }
                            ((a as u32) % (b as u32)) as i32
                        }
                        0x71 => a & b,
                        0x72 => a | b,
                        0x73 => a ^ b,
                        0x74 => a.wrapping_shl(b as u32),
                        0x75 => a.wrapping_shr(b as u32),
                        _ => ((a as u32).wrapping_shr(b as u32)) as i32,
                    };
                    push(&mut stack, i64::from(r))?;
                }
                0x7c..=0x7e => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let r = match op {
                        0x7c => a.wrapping_add(b),
                        0x7d => a.wrapping_sub(b),
                        _ => a.wrapping_mul(b),
                    };
                    push(&mut stack, r)?;
                }
                other => return Err(WasmTrap::UnsupportedOpcode(other)),
            }
        }

        let mut out = Vec::with_capacity(result_arity);
        for _ in 0..result_arity {
            out.push(pop(&mut stack)?);
        }
        out.reverse();
        Ok(out)
    }
}

/// Bir WASM eklenti işlevini yakıt ve bellek sınırları altında çalıştırır.
pub fn execute_wasm_plugin(
    wasm_bytes: &[u8],
    manifest: &PluginManifest,
    func_name: &str,
    args: &[i64],
    input_mem: Option<(usize, &[u8])>,
    max_fuel: u64,
) -> Result<WasmExecResult, WasmTrap> {
    let mut vm = WasmSandbox::new(wasm_bytes, manifest, max_fuel)?;
    if let Some((off, data)) = input_mem {
        vm.write_memory(off, data)?;
    }
    vm.call_export(func_name, args)
}

/// Bir WASM URL yeniden yazıcı eklentisini doğrusal bellek üzerinden çalıştırır:
/// Giriş URL'sini ofset `0`'a yazar, `manifest.entry_export(0, len) -> out_len` çağırır ve
/// ofset `0..out_len` aralığından dönüştürülmüş UTF-8 URL'yi okur.
pub fn run_wasm_url_rewriter(
    wasm_bytes: &[u8],
    manifest: &PluginManifest,
    input_url: &str,
    max_fuel: u64,
) -> Result<(String, WasmExecResult), WasmTrap> {
    let mut vm = WasmSandbox::new(wasm_bytes, manifest, max_fuel)?;
    let in_bytes = input_url.as_bytes();
    vm.write_memory(0, in_bytes)?;
    let exec = vm.call_export(&manifest.entry_export, &[0, in_bytes.len() as i64])?;
    let out_len = exec
        .values
        .first()
        .copied()
        .ok_or_else(|| WasmTrap::InvalidModule("eklenti çıkış uzunluğu döndürmedi".into()))?;
    let out_len = usize::try_from(out_len as i32).map_err(|_| WasmTrap::MemoryOutOfBounds)?;
    let raw = vm.read_memory(0, out_len)?;
    let rewritten = std::str::from_utf8(raw)
        .map_err(|_| WasmTrap::InvalidModule("eklenti çıktısı geçersiz UTF-8".into()))?
        .to_string();
    Ok((rewritten, exec))
}
