//! Import de symboles WLA-DX (`.sym`) et cartographie vers le C généré (M5-C1).
//!
//! Formats reconnus : sections `[labels]` et `[symbols]` de WLA-DX, lignes
//! `BB:AAAA nom` (banque et adresse hexadécimales, commentaires `;` ignorés).
//! Les autres sections (`[definitions]`, `[equates]`, `[source-files]`,
//! `[addr-to-line-mapping]`, …) sont ignorées. Toute ligne malformée dans une
//! section de labels/symboles est une erreur explicite (fail-loud).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::codegen::Manifest;

pub const SYMBOLS_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Label,
    Symbol,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub bank: u8,
    pub addr: u16,
    pub name: String,
    pub kind: SymbolKind,
}

impl Symbol {
    pub fn pc24(&self) -> u32 {
        ((self.bank as u32) << 16) | self.addr as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolTable {
    pub symbols: Vec<Symbol>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolBlockRef {
    pub function: String,
    pub source: String,
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedSymbol {
    pub bank: u8,
    pub addr: String,
    pub pc24: String,
    pub name: String,
    pub kind: SymbolKind,
    /// Blocs dont le point d'entrée est exactement à ce PC (un par mode M/X/E).
    pub blocks: Vec<SymbolBlockRef>,
    /// Bloc précédent le plus proche dans la même banque (étiquette interne ou
    /// donnée à l'intérieur d'un bloc), si le PC n'est pas un début de bloc.
    pub containing: Option<SymbolBlockRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolMapping {
    pub format_version: u32,
    pub rom_fnv1a64: String,
    pub symbol_count: usize,
    pub mapped_count: usize,
    pub symbols: Vec<MappedSymbol>,
}

impl SymbolTable {
    /// Analyse un fichier `.sym` WLA-DX.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut symbols = Vec::new();
        let mut section: Option<String> = None;
        let mut saw_symbol_section = false;
        for (line_no, raw) in text.lines().enumerate() {
            let line = raw.split(';').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                if !line.ends_with(']') {
                    return Err(format!(
                        "ligne {} : en-tête de section mal formé `{line}`",
                        line_no + 1
                    ));
                }
                let name = line[1..line.len() - 1].trim().to_ascii_lowercase();
                if name == "labels" || name == "symbols" {
                    saw_symbol_section = true;
                }
                section = Some(name);
                continue;
            }
            let kind = match section.as_deref() {
                Some("labels") => SymbolKind::Label,
                Some("symbols") => SymbolKind::Symbol,
                _ => continue,
            };
            let mut parts = line.splitn(2, char::is_whitespace);
            let addr_tok = parts.next().unwrap_or("");
            let name = parts.next().unwrap_or("").trim();
            let Some((bank_s, addr_s)) = addr_tok.split_once(':') else {
                return Err(format!(
                    "ligne {} : adresse WLA attendue `BB:AAAA` (obtenu `{addr_tok}`)",
                    line_no + 1
                ));
            };
            if bank_s.is_empty()
                || bank_s.len() > 2
                || addr_s.is_empty()
                || addr_s.len() > 4
                || !bank_s.chars().all(|c| c.is_ascii_hexdigit())
                || !addr_s.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err(format!(
                    "ligne {} : adresse WLA invalide `{addr_tok}` (hexadécimal `BB:AAAA` attendu)",
                    line_no + 1
                ));
            }
            if name.is_empty() {
                return Err(format!("ligne {} : nom de symbole manquant", line_no + 1));
            }
            let bank = u8::from_str_radix(bank_s, 16)
                .map_err(|_| format!("ligne {} : banque invalide `{bank_s}`", line_no + 1))?;
            let addr = u16::from_str_radix(addr_s, 16)
                .map_err(|_| format!("ligne {} : adresse invalide `{addr_s}`", line_no + 1))?;
            symbols.push(Symbol {
                bank,
                addr,
                name: name.to_string(),
                kind,
            });
        }
        if !saw_symbol_section {
            return Err("fichier .sym sans section [labels] ni [symbols]".to_string());
        }
        if symbols.is_empty() {
            return Err("fichier .sym sans symbole".to_string());
        }
        symbols.sort_by(|a, b| {
            a.bank
                .cmp(&b.bank)
                .then_with(|| a.addr.cmp(&b.addr))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(Self { symbols })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("lecture du fichier de symboles {} : {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{} : {e}", path.display()))
    }

    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    /// Cartographie chaque symbole vers les blocs/fichiers du projet généré.
    pub fn map_to_manifest(&self, manifest: &Manifest) -> SymbolMapping {
        let mut mapped_count = 0usize;
        let symbols = self
            .symbols
            .iter()
            .map(|sym| {
                let pc24 = sym.pc24();
                let mut blocks: Vec<SymbolBlockRef> = manifest
                    .blocks
                    .iter()
                    .filter(|b| b.pc24 == pc24)
                    .map(|b| SymbolBlockRef {
                        function: b.function.clone(),
                        source: b.source.clone(),
                        mode: b.mode,
                    })
                    .collect();
                blocks.sort_by(|a, b| a.function.cmp(&b.function).then(a.mode.cmp(&b.mode)));
                let containing = if blocks.is_empty() {
                    manifest
                        .blocks
                        .iter()
                        .filter(|b| b.bank == sym.bank && b.pc24 < pc24)
                        .max_by_key(|b| b.pc24)
                        .map(|b| SymbolBlockRef {
                            function: b.function.clone(),
                            source: b.source.clone(),
                            mode: b.mode,
                        })
                } else {
                    None
                };
                if !blocks.is_empty() || containing.is_some() {
                    mapped_count += 1;
                }
                MappedSymbol {
                    bank: sym.bank,
                    addr: format!("{:04x}", sym.addr),
                    pc24: format!("{pc24:06x}"),
                    name: sym.name.clone(),
                    kind: sym.kind,
                    blocks,
                    containing,
                }
            })
            .collect();
        SymbolMapping {
            format_version: SYMBOLS_FORMAT_VERSION,
            rom_fnv1a64: manifest.rom_fnv1a64.clone(),
            symbol_count: self.symbols.len(),
            mapped_count,
            symbols,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::generate_c;
    use sfcrecomp_core::cartridge::Cartridge;

    fn test_cart() -> Cartridge {
        let mut rom = vec![0u8; 0x8000];
        rom[..8].copy_from_slice(&[0xA9, 0x0F, 0x8D, 0x00, 0x21, 0xEA, 0xEA, 0xEA]);
        let h = &mut rom[0x7FC0..0x8000];
        h[..8].copy_from_slice(b"SYM TEST");
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x19] = 0x01;
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        Cartridge::from_bytes(rom).expect("cartouche synthétique valide")
    }

    #[test]
    fn parses_wla_sections_comments_and_errors() {
        let text = "\
; fichier WLA-DX
[labels]
00:8000 Reset
; commentaire
00:801d loop_main
[definitions]
00:0000 IGNORE_DEF
[source-files]
0001 deadbeef main.asm
[symbols]
7e:0010 wram_var
";
        let table = SymbolTable::parse(text).expect("parse");
        assert_eq!(table.len(), 3);
        assert_eq!(table.symbols[0].name, "Reset");
        assert_eq!(table.symbols[0].pc24(), 0x00_8000);
        assert_eq!(table.symbols[2].name, "wram_var");
        assert_eq!(table.symbols[2].kind, SymbolKind::Symbol);
        assert_eq!(table.symbols[2].pc24(), 0x7E_0010);

        assert!(SymbolTable::parse("[labels]\n00:8000\n").is_err());
        assert!(SymbolTable::parse("[labels]\nzz:8000 x\n").is_err());
        assert!(SymbolTable::parse("[definitions]\n00:0000 x\n").is_err());
        assert!(SymbolTable::parse("[labels]\n").is_err());
    }

    #[test]
    fn maps_symbols_to_generated_blocks() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_symbols_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cart = test_cart();
        let manifest = generate_c(&cart, &dir, "libsfc_game.so").expect("génération C");
        let table = SymbolTable::parse("[labels]\n00:8000 Reset\n00:8003 inside\n").unwrap();
        let mapping = table.map_to_manifest(&manifest);
        assert_eq!(mapping.symbol_count, 2);
        assert_eq!(mapping.mapped_count, 2);
        let reset = mapping.symbols.iter().find(|s| s.name == "Reset").unwrap();
        assert!(!reset.blocks.is_empty(), "reset doit être un début de bloc");
        assert_eq!(reset.blocks[0].source, "bank_00_0.c");
        let inside = mapping.symbols.iter().find(|s| s.name == "inside").unwrap();
        assert!(inside.blocks.is_empty());
        assert!(inside.containing.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
