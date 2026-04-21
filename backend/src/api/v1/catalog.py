from __future__ import annotations

from fastapi import APIRouter, Header

from application.services.i18n_service import get_catalog_section, get_locale_from_header

router = APIRouter(prefix="/catalog", tags=["catalog"])


@router.get("/countries")
async def countries(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "countries")


@router.get("/currencies")
async def currencies(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "currencies")


@router.get("/timezones")
async def timezones(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "timezones")


@router.get("/business-types")
async def business_types(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "business_types")


@router.get("/legal-forms")
async def legal_forms(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "legal_forms")


@router.get("/industries")
async def industries(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "industries")


@router.get("/jurisdictions")
async def jurisdictions(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "jurisdictions")


@router.get("/permissions")
async def permissions(accept_language: str | None = Header(default=None)):
    return get_catalog_section(get_locale_from_header(accept_language), "permissions")
