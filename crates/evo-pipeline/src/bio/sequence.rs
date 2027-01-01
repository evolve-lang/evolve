//! Typed DNA/RNA sequences, FASTA ingestion, and plant stress-response motif scanning.

use serde::Serialize;

use crate::engine::StageError;

/// Alphabet strictness for DNA/RNA parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AlphabetMode {
    /// Core nucleotide alphabet: `A, C, G, T, N` (or `U` for RNA).
    Strict,
    /// Full IUPAC nucleotide alphabet including degenerate ambiguity codes.
    Iupac,
}

/// Validated DNA sequence (stored uppercase).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnaSequence {
    bases: String,
    mode: AlphabetMode,
}

/// Validated RNA sequence (stored uppercase).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RnaSequence {
    bases: String,
    mode: AlphabetMode,
}

/// One parsed FASTA entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FastaRecord {
    pub id: String,
    pub description: String,
    pub sequence: DnaSequence,
}

/// Plant abiotic stress regulatory motif counts found on a DNA locus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StressMotifProfile {
    /// Dehydration-Responsive Element / C-Repeat (`CCGAC`), bound by DREB/CBF factors.
    pub dre_crt: usize,
    /// Abscisic Acid-Responsive Element (`ACGTG`), core drought/osmotic signaling motif.
    pub abre: usize,
    /// Heat-Shock Element (`GAAnnTTC`), bound by heat-shock transcription factors (HSF).
    pub hse: usize,
    /// MYB drought-inducible stomatal-control motif (`TAACTG`).
    pub myb: usize,
}

impl StressMotifProfile {
    pub fn total_drought_motifs(&self) -> usize {
        self.dre_crt + self.abre + self.myb
    }

    pub fn total_heat_motifs(&self) -> usize {
        self.hse
    }
}

impl DnaSequence {
    pub fn parse(raw: &str, mode: AlphabetMode) -> Result<Self, StageError> {
        let mut bases = String::with_capacity(raw.len());
        for (idx, ch) in raw.chars().enumerate() {
            if ch.is_ascii_whitespace() {
                continue;
            }
            let up = ch.to_ascii_uppercase();
            if is_valid_dna(up, mode) {
                bases.push(up);
            } else {
                return Err(StageError::new(
                    "bio.InvalidSequence",
                    format!("invalid DNA base `{ch}` at offset {idx} for mode {mode:?}"),
                ));
            }
        }
        if bases.is_empty() {
            return Err(StageError::new(
                "bio.InvalidSequence",
                "DNA sequence is empty",
            ));
        }
        Ok(Self { bases, mode })
    }

    pub fn as_str(&self) -> &str {
        &self.bases
    }

    pub fn len(&self) -> usize {
        self.bases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bases.is_empty()
    }

    pub fn mode(&self) -> AlphabetMode {
        self.mode
    }

    /// Fraction of `G` and `C` bases over non-ambiguous `A/C/G/T` bases.
    pub fn gc_content(&self) -> f64 {
        let mut gc = 0usize;
        let mut acgt = 0usize;
        for b in self.bases.bytes() {
            match b {
                b'G' | b'C' => {
                    gc += 1;
                    acgt += 1;
                }
                b'A' | b'T' => acgt += 1,
                _ => {}
            }
        }
        if acgt == 0 {
            0.0
        } else {
            gc as f64 / acgt as f64
        }
    }

    /// Reverse complement on the opposite strand (handles IUPAC ambiguity codes).
    pub fn reverse_complement(&self) -> Self {
        let bases = self
            .bases
            .chars()
            .rev()
            .map(complement_dna)
            .collect::<String>();
        Self {
            bases,
            mode: self.mode,
        }
    }

    /// Transcribe DNA coding strand to RNA (`T` -> `U`).
    pub fn transcribe_to_rna(&self) -> RnaSequence {
        RnaSequence {
            bases: self.bases.replace('T', "U"),
            mode: self.mode,
        }
    }

    /// Counts overlapping exact occurrences of an uppercase DNA motif on both strands.
    pub fn count_motif_both_strands(&self, motif: &str) -> usize {
        let forward = count_overlapping(&self.bases, motif);
        let rc = self.reverse_complement();
        if rc.bases == self.bases {
            forward
        } else {
            forward + count_overlapping(&rc.bases, motif)
        }
    }

    /// Scans for canonical plant drought & heat regulatory promoter motifs.
    pub fn scan_stress_motifs(&self) -> StressMotifProfile {
        let rc = self.reverse_complement();
        StressMotifProfile {
            dre_crt: count_overlapping(&self.bases, "CCGAC")
                + count_overlapping(&rc.bases, "CCGAC"),
            abre: count_overlapping(&self.bases, "ACGTG") + count_overlapping(&rc.bases, "ACGTG"),
            hse: count_hse(&self.bases) + count_hse(&rc.bases),
            myb: count_overlapping(&self.bases, "TAACTG") + count_overlapping(&rc.bases, "TAACTG"),
        }
    }
}

impl RnaSequence {
    pub fn parse(raw: &str, mode: AlphabetMode) -> Result<Self, StageError> {
        let mut bases = String::with_capacity(raw.len());
        for (idx, ch) in raw.chars().enumerate() {
            if ch.is_ascii_whitespace() {
                continue;
            }
            let up = ch.to_ascii_uppercase();
            if is_valid_rna(up, mode) {
                bases.push(up);
            } else {
                return Err(StageError::new(
                    "bio.InvalidSequence",
                    format!("invalid RNA base `{ch}` at offset {idx} for mode {mode:?}"),
                ));
            }
        }
        if bases.is_empty() {
            return Err(StageError::new(
                "bio.InvalidSequence",
                "RNA sequence is empty",
            ));
        }
        Ok(Self { bases, mode })
    }

    pub fn as_str(&self) -> &str {
        &self.bases
    }

    pub fn len(&self) -> usize {
        self.bases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bases.is_empty()
    }
}

/// Parses a single FASTA text block (`>id description\nSEQ...`) into a [`FastaRecord`].
pub fn parse_fasta_record(raw: &str, mode: AlphabetMode) -> Result<FastaRecord, StageError> {
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
    let Some(header) = lines.next() else {
        return Err(StageError::new(
            "bio.InvalidFasta",
            "empty FASTA record".to_string(),
        ));
    };
    let Some(rest) = header.trim().strip_prefix('>') else {
        return Err(StageError::new(
            "bio.InvalidFasta",
            "FASTA header must start with `>`",
        ));
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let id = parts.next().unwrap_or("").trim().to_string();
    if id.is_empty() {
        return Err(StageError::new(
            "bio.InvalidFasta",
            "FASTA header is missing an accession identifier",
        ));
    }
    let description = parts.next().unwrap_or("").trim().to_string();
    let seq_body: String = lines.map(str::trim).collect();
    let sequence = DnaSequence::parse(&seq_body, mode)?;
    Ok(FastaRecord {
        id,
        description,
        sequence,
    })
}

fn is_valid_dna(ch: char, mode: AlphabetMode) -> bool {
    match mode {
        AlphabetMode::Strict => matches!(ch, 'A' | 'C' | 'G' | 'T' | 'N'),
        AlphabetMode::Iupac => matches!(
            ch,
            'A' | 'C' | 'G' | 'T' | 'N' | 'R' | 'Y' | 'S' | 'W' | 'K' | 'M' | 'B' | 'D' | 'H' | 'V'
        ),
    }
}

fn is_valid_rna(ch: char, mode: AlphabetMode) -> bool {
    match mode {
        AlphabetMode::Strict => matches!(ch, 'A' | 'C' | 'G' | 'U' | 'N'),
        AlphabetMode::Iupac => matches!(
            ch,
            'A' | 'C' | 'G' | 'U' | 'N' | 'R' | 'Y' | 'S' | 'W' | 'K' | 'M' | 'B' | 'D' | 'H' | 'V'
        ),
    }
}

fn complement_dna(ch: char) -> char {
    match ch {
        'A' => 'T',
        'T' => 'A',
        'C' => 'G',
        'G' => 'C',
        'R' => 'Y',
        'Y' => 'R',
        'S' => 'S',
        'W' => 'W',
        'K' => 'M',
        'M' => 'K',
        'B' => 'V',
        'V' => 'B',
        'D' => 'H',
        'H' => 'D',
        other => other,
    }
}

fn count_overlapping(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    (0..=hb.len() - nb.len())
        .filter(|&i| &hb[i..i + nb.len()] == nb)
        .count()
}

/// Counts `GAAnnTTC` heat-shock elements (8-mer where positions 3..5 can be any base).
fn count_hse(seq: &str) -> usize {
    let b = seq.as_bytes();
    if b.len() < 8 {
        return 0;
    }
    (0..=b.len() - 8)
        .filter(|&i| &b[i..i + 3] == b"GAA" && &b[i + 5..i + 8] == b"TTC")
        .count()
}
