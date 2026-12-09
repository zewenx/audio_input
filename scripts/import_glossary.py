#!/usr/bin/env python3
"""Import a markdown glossary into Audio Input's vocabulary config.

Parses bold list items (- **term**〔tag〕: definition) and merges the terms
into settings.json's vocabulary array (deduped, order preserved).

Usage: import_glossary.py <glossary.md> [settings.json]
       settings.json defaults to ~/Library/Application Support/io.github.zewenx.audio-input/settings.json
"""
import json
import re
import sys
from pathlib import Path

TAG = re.compile(r"〔[^〕]*〕")


def extract_terms(md_text: str) -> list[str]:
    terms = []
    seen = set()
    for m in re.finditer(r"^\s*[-*]\s*\*\*(.+?)\*\*", md_text, re.M):
        term = TAG.sub("", m.group(1)).strip()
        if not term or term in seen:
            continue
        seen.add(term)
        terms.append(term)
    return terms


def extract_plain(text: str) -> list[str]:
    """One term per line (for supplementary word lists)."""
    terms = []
    seen = set()
    for line in text.splitlines():
        term = line.strip()
        if not term or term.startswith("#") or term in seen:
            continue
        seen.add(term)
        terms.append(term)
    return terms


def main() -> None:
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    md = Path(sys.argv[1]).read_text(encoding="utf-8")
    settings_path = Path(sys.argv[2]) if len(sys.argv) > 2 else (
        Path.home() / "Library/Application Support/io.github.zewenx.audio-input/settings.json"
    )

    if "**" in md:
        terms = extract_terms(md)
    else:
        terms = extract_plain(md)
    if not terms:
        sys.exit("No terms found (bold list items or one-per-line)")

    settings = json.loads(settings_path.read_text(encoding="utf-8")) if settings_path.exists() else {}
    vocab = settings.get("vocabulary", [])
    added = [t for t in terms if t not in vocab]
    settings["vocabulary"] = vocab + added
    settings_path.write_text(
        json.dumps(settings, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    print(f"terms in glossary: {len(terms)}, newly added: {len(added)}, total vocabulary: {len(settings['vocabulary'])}")
    print("sample:", "、".join(terms[:8]))


if __name__ == "__main__":
    main()
