//! A byte limit alone allows millions of tiny JSON arrays or objects to
//! inflate into gigabytes of allocations. Charge for each value as it is
//! parsed, with extra room for container allocations and object keys.
use anyhow::{Result, ensure};
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

const UNITS: usize = 4 * 1024 * 1024;
const ARRAY: usize = 4;
const OBJECT: usize = 20;
const TOO_LARGE: &str = "Too many values in saved JSON.";

pub(crate) fn parse(bytes: &[u8]) -> Result<Value> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let value = Budget(UNITS).deserialize(&mut reader)?;
    reader.end()?;
    Ok(value)
}

// Validate writes against the same limits without cloning a project or index.
pub(crate) fn check(value: &Value) -> Result<()> {
    Budget(UNITS).check(value, 0)
}

pub(crate) fn check_rows(rows: &[&Value]) -> Result<()> {
    let mut budget = Budget(UNITS - 1 - ARRAY);
    rows.iter().try_for_each(|row| budget.check(row, 1))
}

struct Budget(usize);

impl Budget {
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.0 = self.0.checked_sub(count).ok_or(TOO_LARGE)?;
        Ok(())
    }

    fn check(&mut self, value: &Value, depth: usize) -> Result<()> {
        let weight = match value {
            Value::Array(_) => ARRAY,
            Value::Object(map) => OBJECT + map.len(),
            _ => 0,
        };
        self.charge(1 + weight).map_err(anyhow::Error::msg)?;
        // serde_json permits up to 127 levels of nested containers.
        ensure!(
            weight == 0 || depth < 127,
            "Saved JSON is too deeply nested."
        );
        match value {
            Value::Array(items) => items.iter().try_for_each(|v| self.check(v, depth + 1)),
            Value::Object(map) => map.values().try_for_each(|v| self.check(v, depth + 1)),
            _ => Ok(()),
        }
    }
}

impl<'de> DeserializeSeed<'de> for &mut Budget {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        self.charge(1).map_err(D::Error::custom)?;
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for &mut Budget {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        self.charge(ARRAY).map_err(S::Error::custom)?;
        let mut items = Vec::new();
        while let Some(value) = seq.next_element_seed(&mut *self)? {
            items.push(value);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<M: MapAccess<'de>>(self, mut pairs: M) -> Result<Value, M::Error> {
        self.charge(OBJECT).map_err(M::Error::custom)?;
        let mut map = Map::new();
        while let Some(key) = pairs.next_key::<String>()? {
            self.charge(1).map_err(M::Error::custom)?;
            if map.contains_key(&key) {
                return Err(M::Error::custom("Ambiguous duplicate JSON key."));
            }
            map.insert(key, pairs.next_value_seed(&mut *self)?);
        }
        Ok(Value::Object(map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_budgets_agree_on_reads_and_writes() -> Result<()> {
        let input = br#"[{"array":[0,1,-2.5],"a":null,"b":true,"c":"\"{}[]"}]"#;
        let ordinary: Value = serde_json::from_slice(input)?;
        assert_eq!(parse(input)?, ordinary);
        let mut budget = Budget(UNITS);
        budget.check(&ordinary, 0)?;
        let used = UNITS - budget.0;
        let parse_small =
            |n| Budget(n).deserialize(&mut serde_json::Deserializer::from_slice(input));
        assert_eq!(parse_small(used)?, ordinary);
        assert!(parse_small(used - 1).is_err());
        assert!(parse(b"{}{}").is_err());
        assert!(parse(br#"{"id":1,"\u0069d":2}"#).is_err());
        Ok(())
    }
}
