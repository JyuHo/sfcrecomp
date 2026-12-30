//! APU SNES : SPC700, ARAM 64 Ko et S-DSP.
//!
//! Prévu au jalon M3 : interpréteur SPC700, timers, ports `$2140–$217F`,
//! DSP (BRR, ADSR, écho/FIR, bruit, pitch modulation, interpolation
//! gaussienne), sortie 32 kHz. L'APU avance en lockstep avec le 65816
//! (aucun thread audio séparé dans le cœur, voir ADR 0002).
