//! Bus mémoire de la SNES.
//!
//! Prévu aux jalons M1–M2 : WRAM 128 Ko et miroirs, ROM LoROM/HiROM, open bus,
//! registres I/O, `$4202/$4203` (mul/div), timers, DMA/HDMA, ports APU.
//! Toute lecture/écriture passe par ce bus ; le PPU et l'APU sont rattrapés
//! avant les accès qui les concernent (voir ADR 0002).
