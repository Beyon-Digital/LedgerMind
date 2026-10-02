//! Wire serde for the exact value types (contract §17.1).
//!
//! Kept in its own module so the pure-domain files (`values`, `entity`,
//! `books`, `calendar`) compile in test crates that do not have `serde` as
//! a direct dependency (see proposals/P04/registration.md — the container
//! suite `#[path]`-includes the dep-light files).
//!
//! Encoding contract: every quantity is a **string-encoded decimal** (never
//! a JSON number — floats may not represent the value), every currency an
//! ISO alpha-3 string, every date ISO `YYYY-MM-DD`. Deserialization always
//! re-runs the checked constructor — the wire can never smuggle an
//! out-of-bounds value past the type.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::values::{
    AccountingDate, ConversionDirection, CurrencyCode, CurrencyConversion, FxRate, Money,
    Percentage, Quantity, RoundedAmount, RoundingMode, UnitPrice,
};

// ---------------------------------------------------------------------------
// currency + date — string forms
// ---------------------------------------------------------------------------

impl Serialize for CurrencyCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CurrencyCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        CurrencyCode::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for AccountingDate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_db_string())
    }
}

impl<'de> Deserialize<'de> for AccountingDate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        AccountingDate::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------
// decimal carriers — "{amount, currency?}" object forms, amount as string
// ---------------------------------------------------------------------------

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Money", 2)?;
        st.serialize_field("amount", &self.amount().to_string())?;
        st.serialize_field("currency", &self.currency())?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            amount: String,
            currency: CurrencyCode,
        }
        let Raw { amount, currency } = Raw::deserialize(d)?;
        Money::parse(&amount, currency).map_err(serde::de::Error::custom)
    }
}

impl Serialize for UnitPrice {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("UnitPrice", 2)?;
        st.serialize_field("amount", &self.amount().to_string())?;
        st.serialize_field("currency", &self.currency())?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for UnitPrice {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            amount: String,
            currency: CurrencyCode,
        }
        let Raw { amount, currency } = Raw::deserialize(d)?;
        UnitPrice::parse(&amount, currency).map_err(serde::de::Error::custom)
    }
}

impl Serialize for FxRate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("FxRate", 3)?;
        st.serialize_field("value", &self.value().to_string())?;
        st.serialize_field("base", &self.base)?;
        st.serialize_field("quote", &self.quote)?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for FxRate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            value: String,
            base: CurrencyCode,
            quote: CurrencyCode,
        }
        let Raw { value, base, quote } = Raw::deserialize(d)?;
        FxRate::parse(&value, base, quote).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Quantity {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.value().to_string())
    }
}

impl<'de> Deserialize<'de> for Quantity {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Quantity::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Percentage {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.value().to_string())
    }
}

impl<'de> Deserialize<'de> for Percentage {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Percentage::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------
// enums + records
// ---------------------------------------------------------------------------

impl Serialize for ConversionDirection {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            ConversionDirection::BaseToQuote => "BASE_TO_QUOTE",
            ConversionDirection::QuoteToBase => "QUOTE_TO_BASE",
        })
    }
}

impl<'de> Deserialize<'de> for ConversionDirection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match String::deserialize(d)?.as_str() {
            "BASE_TO_QUOTE" => Ok(ConversionDirection::BaseToQuote),
            "QUOTE_TO_BASE" => Ok(ConversionDirection::QuoteToBase),
            other => Err(serde::de::Error::custom(format!(
                "unknown conversion direction {other:?}"
            ))),
        }
    }
}

impl Serialize for RoundingMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RoundingMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match String::deserialize(d)?.as_str() {
            "HALF_EVEN" => Ok(RoundingMode::HalfEven),
            other => Err(serde::de::Error::custom(format!(
                "unknown rounding mode {other:?}"
            ))),
        }
    }
}

impl Serialize for RoundedAmount {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("RoundedAmount", 2)?;
        st.serialize_field("amount", &self.amount)?;
        st.serialize_field("residual", &self.residual.to_string())?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for RoundedAmount {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            amount: Money,
            residual: String,
        }
        let Raw { amount, residual } = Raw::deserialize(d)?;
        let residual = residual
            .parse()
            .map_err(|_| serde::de::Error::custom("residual: malformed decimal"))?;
        Ok(RoundedAmount { amount, residual })
    }
}

impl Serialize for CurrencyConversion {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("CurrencyConversion", 8)?;
        st.serialize_field("source_amount", &self.source_amount.to_string())?;
        st.serialize_field("source_currency", &self.source_currency)?;
        st.serialize_field("functional_amount", &self.functional_amount.to_string())?;
        st.serialize_field("functional_currency", &self.functional_currency)?;
        st.serialize_field("direction", &self.direction)?;
        st.serialize_field("rate", &self.rate)?;
        st.serialize_field("rounding_mode", &self.rounding_mode)?;
        st.serialize_field("rounding_residual", &self.rounding_residual.to_string())?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for CurrencyConversion {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            source_amount: String,
            source_currency: CurrencyCode,
            functional_amount: String,
            functional_currency: CurrencyCode,
            direction: ConversionDirection,
            rate: FxRate,
            rounding_mode: RoundingMode,
            rounding_residual: String,
        }
        let r = Raw::deserialize(d)?;
        let parse = |s: &str, f: &str| {
            s.parse()
                .map_err(|_| serde::de::Error::custom(format!("{f}: malformed decimal")))
        };
        Ok(CurrencyConversion {
            source_amount: parse(&r.source_amount, "source_amount")?,
            source_currency: r.source_currency,
            functional_amount: parse(&r.functional_amount, "functional_amount")?,
            functional_currency: r.functional_currency,
            direction: r.direction,
            rate: r.rate,
            rounding_mode: r.rounding_mode,
            rounding_residual: parse(&r.rounding_residual, "rounding_residual")?,
        })
    }
}
