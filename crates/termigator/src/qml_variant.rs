//! `serde_json::Value` ↔ `QVariant` for the invokables that hand structured data to QML (an
//! object becomes a `QVariantMap`, an array a `QVariantList`, so QML reads properties instead
//! of parsing JSON strings) and for the ones QML calls with structured data.

use cxx_qt_lib::{QList, QMap, QMapPair_QString_QVariant, QMetaTypeType, QString, QVariant};
use serde_json::Value as J;

/// `json` as a `QVariant`: an object is a `QVariantMap`, an array a `QVariantList`, a string,
/// a bool and a number keep their type, `null` becomes the invalid (default) variant.
pub fn from_json(json: &J) -> QVariant {
    match json {
        J::Null => QVariant::default(),
        J::Bool(b) => QVariant::from(b),
        J::Number(n) => match n.as_i64() {
            Some(i) => QVariant::from(&i),
            None => QVariant::from(&n.as_f64().unwrap_or(0.0)),
        },
        J::String(s) => QVariant::from(&QString::from(s.as_str())),
        J::Array(a) => QVariant::from(&a.iter().map(from_json).collect::<QList<QVariant>>()),
        J::Object(o) => QVariant::from(
            &o.iter()
                .map(|(k, v)| (QString::from(k.as_str()), from_json(v)))
                .collect::<QMap<QMapPair_QString_QVariant>>(),
        ),
    }
}

/// Inverse of [`from_json`]: a `QVariant` as `serde_json::Value`. A `QVariantMap` becomes an
/// object, a `QVariantList` an array, a string, a bool and a number keep their type, `null`
/// (and anything else) becomes the JSON `null`. The stored type decides: `QVariant` converts
/// between types (a non-empty string would become `true`), which JSON never does.
pub fn to_json(v: &QVariant) -> J {
    match v.type_id() {
        QMetaTypeType::Bool => v.value::<bool>().map_or(J::Null, J::Bool),
        QMetaTypeType::Int
        | QMetaTypeType::LongLong
        | QMetaTypeType::Long
        | QMetaTypeType::Short => v.value::<i64>().map_or(J::Null, J::from),
        QMetaTypeType::UInt
        | QMetaTypeType::ULongLong
        | QMetaTypeType::ULong
        | QMetaTypeType::UShort
        | QMetaTypeType::UChar => v.value::<u64>().map_or(J::Null, J::from),
        QMetaTypeType::Double | QMetaTypeType::Float => v.value::<f64>().map_or(J::Null, J::from),
        QMetaTypeType::QString => v
            .value::<QString>()
            .map_or(J::Null, |s| J::String(s.to_string())),
        // A type [`from_json`] does not produce (QML may hand a QVariant parameter an array
        // or an object wrapped as a `QJSValue`) is read as a list, a map or a string —
        // conversions JSON cannot confuse with the exact ones above; a wrapped scalar is
        // not guessed.
        _ => v
            .value::<QList<QVariant>>()
            .map(|l| J::Array(l.iter().map(to_json).collect()))
            .or_else(|| {
                v.value::<QMap<QMapPair_QString_QVariant>>().map(|m| {
                    J::Object(m.iter().map(|(k, v)| (k.to_string(), to_json(v))).collect())
                })
            })
            .or_else(|| v.value::<QString>().map(|s| J::String(s.to_string())))
            .unwrap_or(J::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_becomes_a_map_of_lists_and_scalars() {
        let j: J = serde_json::from_str(
            r#"{"a": [1, 2.5, true, "x", null], "b": {"c": false}, "d": "s"}"#,
        )
        .unwrap();
        let v = from_json(&j);
        assert!(!v.is_null());
        let map = v.value::<QMap<QMapPair_QString_QVariant>>().unwrap();
        assert_eq!(map.len(), 3);

        let list = map
            .get(&QString::from("a"))
            .unwrap()
            .value::<QList<QVariant>>()
            .unwrap();
        assert_eq!(list.len(), 5);
        assert_eq!(list.get(0).unwrap().value::<i64>(), Some(1));
        assert_eq!(list.get(1).unwrap().value::<f64>(), Some(2.5));
        assert_eq!(list.get(2).unwrap().value::<bool>(), Some(true));
        assert_eq!(
            list.get(3).unwrap().value::<QString>(),
            Some(QString::from("x"))
        );
        assert!(list.get(4).unwrap().is_null());

        let inner = map
            .get(&QString::from("b"))
            .unwrap()
            .value::<QMap<QMapPair_QString_QVariant>>()
            .unwrap();
        assert_eq!(
            inner.get(&QString::from("c")).unwrap().value::<bool>(),
            Some(false)
        );

        assert_eq!(
            map.get(&QString::from("d")).unwrap().value::<QString>(),
            Some(QString::from("s"))
        );
    }

    #[test]
    fn null_becomes_the_default_variant() {
        assert!(from_json(&J::Null).is_null());
    }

    #[test]
    fn variant_round_trips_through_json() {
        let j: J = serde_json::from_str(
            r#"{"a": [1, 2.5, true, "x", null], "b": {"c": false}, "d": "s", "e": 7}"#,
        )
        .unwrap();
        assert_eq!(to_json(&from_json(&j)), j);
        assert_eq!(to_json(&QVariant::default()), J::Null);
        // A list at the top level (what QML passes for an array of tab descriptions).
        let list: J =
            serde_json::from_str(r#"[{"title": "t", "excluded": true}, null, 3]"#).unwrap();
        assert_eq!(to_json(&from_json(&list)), list);
    }
}
