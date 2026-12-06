# Terminal font

`JetBrainsMono-Regular.ttf` and `JetBrainsMono-Bold.ttf`: JetBrains Mono, copyright 2020
JetBrains s.r.o. These copies come from Debian's `fonts-jetbrains-mono` package. Its
copyright file lists them under the Apache License 2.0. Current upstream releases use the SIL
Open Font License 1.1. Both licences allow the font to be shipped inside the app.

The terminal draws every cell with this font (Stage 1.2, ADR 0011). It has no CJK glyphs:
characters it lacks are drawn as an outlined box, in the cell width the terminal model gives
them. Fallback fonts are planned for a later step.
