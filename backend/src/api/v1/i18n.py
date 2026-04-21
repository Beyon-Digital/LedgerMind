from __future__ import annotations

from fastapi import APIRouter, Header

from application.services.i18n_service import get_catalog, get_locale_from_header

router = APIRouter(prefix="/i18n", tags=["i18n"])


@router.get("/catalog")
async def catalog(accept_language: str | None = Header(default=None)):
    locale = get_locale_from_header(accept_language)
    return get_catalog(locale)
