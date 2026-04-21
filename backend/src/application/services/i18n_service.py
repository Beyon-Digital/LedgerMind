from __future__ import annotations

import json
from functools import lru_cache
from pathlib import Path

LOCALES_DIR = Path(__file__).parent.parent.parent / "i18n"
SUPPORTED_LOCALES = ["en", "es", "de", "fr", "hi", "ar"]
DEFAULT_LOCALE = "en"

# Pre-compute static paths from known locale names — never derived from user input
_LOCALE_PATHS: dict[str, Path] = {loc: LOCALES_DIR / f"{loc}.json" for loc in SUPPORTED_LOCALES}


@lru_cache(maxsize=20)
def _load_locale(locale: str) -> dict:
    path = _LOCALE_PATHS.get(locale) or _LOCALE_PATHS[DEFAULT_LOCALE]
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def get_locale_from_header(accept_language: str | None) -> str:
    if not accept_language:
        return DEFAULT_LOCALE
    for part in accept_language.split(","):
        lang = part.split(";")[0].strip().lower()[:2]
        if lang in SUPPORTED_LOCALES:
            return lang
    return DEFAULT_LOCALE


def get_catalog(locale: str) -> dict:
    return _load_locale(locale)


def get_catalog_section(locale: str, section: str) -> list | dict:
    catalog = _load_locale(locale)
    return catalog.get(section, [])
