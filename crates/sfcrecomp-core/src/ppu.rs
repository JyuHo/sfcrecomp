//! PPU SNES (S-PPU1 / S-PPU2).
//!
//! Prévu au jalon M2 : rendu à la dot, modes BG 0–7, sprites, CGRAM/VRAM/OAM
//! et latches, fenêtres, color math, mosaic, hi-res/pseudo-hi-res, interlace,
//! overscan, brightness, NMI/VBlank, IRQ H/V, open bus.
//!
//! Le PPU vit dans Rust et rend un framebuffer RGB24 ; le frontend SDL3
//! l'affiche. Le CPU rattrape le PPU à la dot avant chaque accès registre.
