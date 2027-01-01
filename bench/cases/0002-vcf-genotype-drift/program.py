"""Baseline plant-genomics VCF genotype alternate-allele dosage parser.

Worked for two field seasons when the sequencing facility emitted only
unphased biallelic diploid calls (`0/0`, `0/1`, `1/1`).
"""


def parse_genotype_dosage(raw: str) -> float | None:
    parts = raw.strip().split("/")
    if len(parts) != 2 or any(p not in ("0", "1") for p in parts):
        raise ValueError(f"unsupported VCF genotype: {raw!r}")
    return float(int(parts[0]) + int(parts[1]))
