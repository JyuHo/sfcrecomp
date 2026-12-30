//! CPU 65816 : état et interpréteur de référence.
//!
//! Prévu au jalon M1 : modes natif et émulation, M/X 8/16 bits, adressages,
//! BCD, `WAI`/`STP`, NMI/IRQ/BRK/COP, cycles exacts.
//!
//! L'interpréteur reste le filet de sécurité de la recompilation (M4) et
//! l'oracle interne face à Mesen2.
