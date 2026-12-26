use crate::service::{vectordb as pbuf, vectordb::filter::FilterType};
use defs::{FieldCondition, Filter, FilterMode, FilterOp};
use index::payload::FieldType as PayloadFieldType;
use serde_json::{Map, Value as Json}; //imp thing to keep in mind, done to not get confused with the grpc Value
use std::collections::HashMap;

pub fn value_to_json(v: pbuf::Value) -> Result<Json, String> {
    use pbuf::value::Kind;
    let json = match v.kind {
        None | Some(Kind::NullValue(_)) => Json::Null,
        Some(Kind::BoolValue(b)) => Json::Bool(b),
        Some(Kind::IntegerValue(i)) => Json::Number(i.into()),
        Some(Kind::UintValue(u)) => Json::Number(u.into()),
        Some(Kind::DoubleValue(d)) => Json::Number(
            serde_json::Number::from_f64(d)
                .ok_or_else(|| "non-finite double cannot be represented as JSON".to_string())?,
        ),
        Some(Kind::StringValue(s)) => Json::String(s),
        Some(Kind::ListValue(l)) => Json::Array(
            l.values
                .into_iter()
                .map(value_to_json)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(Kind::StructValue(s)) => Json::Object(struct_to_json(s)?),
    };
    Ok(json)
}

fn struct_to_json(s: pbuf::Struct) -> Result<Map<String, Json>, String> {
    s.fields
        .into_iter()
        .map(|(k, v)| Ok((k, value_to_json(v)?)))
        .collect()
}

pub fn proto_map_to_json(m: HashMap<String, pbuf::Value>) -> Result<Map<String, Json>, String> {
    m.into_iter()
        .map(|(k, v)| Ok((k, value_to_json(v)?)))
        .collect()
}

pub fn filter_mode_from_proto(mode: i32) -> Result<FilterMode, String> {
    match pbuf::FilterMode::try_from(mode) {
        Ok(pbuf::FilterMode::NoFilter) => Ok(FilterMode::NoFilter),
        Ok(pbuf::FilterMode::Post) => Ok(FilterMode::Post),
        Ok(pbuf::FilterMode::Inline) => Ok(FilterMode::Inline),
        Ok(pbuf::FilterMode::Pre) => Ok(FilterMode::Pre),
        Err(_) => Err(format!("unknown filter_mode: {mode}")),
    }
}

pub fn filter_op_from_proto(op: i32) -> FilterOp {
    match pbuf::FilterOp::try_from(op) {
        Ok(pbuf::FilterOp::Eq) | Err(_) => FilterOp::Eq,
        Ok(pbuf::FilterOp::Neq) => FilterOp::Neq,
        Ok(pbuf::FilterOp::Lt) => FilterOp::Lt,
        Ok(pbuf::FilterOp::Leq) => FilterOp::Leq,
        Ok(pbuf::FilterOp::Gt) => FilterOp::Gt,
        Ok(pbuf::FilterOp::Gteq) => FilterOp::Gteq,
        Ok(pbuf::FilterOp::In) => FilterOp::In,
        Ok(pbuf::FilterOp::Exists) => FilterOp::Exists,
        Ok(pbuf::FilterOp::NotExists) => FilterOp::NotExists,
    }
}

pub fn filter_from_proto(f: pbuf::Filter) -> Result<Option<Filter>, String> {
    let Some(filter_type) = f.filter_type else {
        return Ok(None);
    };
    let filter = match filter_type {
        FilterType::Condition(c) => Filter::Condition(FieldCondition {
            key: c.key,
            op: filter_op_from_proto(c.op),
            value: c.value.map(value_to_json).transpose()?,
        }),
        FilterType::And(l) => Filter::And(filter_list_from_proto(l)?),
        FilterType::Or(l) => Filter::Or(filter_list_from_proto(l)?),
        FilterType::Xor(l) => Filter::Xor(filter_list_from_proto(l)?),
        FilterType::Not(f) => {
            Filter::Not(Box::new(filter_from_proto(*f)?.ok_or_else(|| {
                "nested `not` filter has no condition".to_string()
            })?))
        }
    };
    Ok(Some(filter))
}

fn filter_list_from_proto(l: pbuf::FilterList) -> Result<Vec<Filter>, String> {
    let mut filters = Vec::with_capacity(l.filters.len());
    for f in l.filters {
        if let Some(f) = filter_from_proto(f)? {
            filters.push(f);
        }
    }
    Ok(filters)
}

pub fn json_to_value(v: &Json) -> Result<pbuf::Value, String> {
    use pbuf::value::Kind;
    let kind = match v {
        Json::Null => Kind::NullValue(false),
        Json::Bool(b) => Kind::BoolValue(*b),
        Json::Number(n) if n.is_f64() => {
            let f = n
                .as_f64()
                .ok_or_else(|| format!("number cannot be represented as f64: {n}"))?;
            Kind::DoubleValue(f)
        }
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Kind::IntegerValue(i)
            } else if let Some(u) = n.as_u64() {
                Kind::UintValue(u)
            } else {
                return Err(format!("number cannot be represented: {n}"));
            }
        }
        Json::String(s) => Kind::StringValue(s.clone()),
        Json::Array(a) => Kind::ListValue(pbuf::ListValue {
            values: a.iter().map(json_to_value).collect::<Result<Vec<_>, _>>()?,
        }),
        Json::Object(o) => Kind::StructValue(pbuf::Struct {
            fields: json_map_to_proto(o)?,
        }),
    };
    Ok(pbuf::Value { kind: Some(kind) })
}

pub fn json_map_to_proto(m: &Map<String, Json>) -> Result<HashMap<String, pbuf::Value>, String> {
    m.iter()
        .map(|(k, v)| Ok((k.clone(), json_to_value(v)?)))
        .collect()
}

pub fn field_type_from_proto(value: i32) -> Result<PayloadFieldType, String> {
    match pbuf::FieldType::try_from(value) {
        Ok(pbuf::FieldType::Keyword) => Ok(PayloadFieldType::Keyword),
        Ok(pbuf::FieldType::Integer) => Ok(PayloadFieldType::Integer),
        Ok(pbuf::FieldType::Float) => Ok(PayloadFieldType::Float),
        Ok(pbuf::FieldType::Bool) => Ok(PayloadFieldType::Bool),
        Err(_) => Err(format!("unknown field_type: {value}")),
    }
}

// if nned to send in structured form
// pub fn field_type_to_proto(value: PayloadFieldType) -> pbuf::FieldType {
//     match value {
//         PayloadFieldType::Keyword => pbuf::FieldType::Keyword,
//         PayloadFieldType::Integer => pbuf::FieldType::Integer,
//         PayloadFieldType::Float => pbuf::FieldType::Float,
//         PayloadFieldType::Bool => pbuf::FieldType::Bool,
//     }
// }
