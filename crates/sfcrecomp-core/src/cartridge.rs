//! Chargement et description d'une cartouche SNES.
//!
//! Prévu au jalon M1 :
//! - détection du header copier de 512 octets (`.smc` vs `.sfc`) ;
//! - mappings LoROM / HiROM (ExHiROM en M6), tailles, miroirs, SRAM ;
//! - vecteurs 65816 (reset, NMI, IRQ, BRK, COP) ;
//! - identification par SHA-256 / CRC32 et base de cartouches (M5).
