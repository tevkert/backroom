//! `filters` arguments: parsing a list tool's field comparisons.

use super::*;

/// The MCP `filters` argument as kernel conditions (the kernel checks fields before operators and
/// operands, so hidden fields answer like unknown ones) and named-filter inputs (non-object
/// entries, typed JSON; the kernel resolves every name in one place).
pub(crate) type ParsedFilters = (Vec<enforce::Condition>, Vec<(String, Value)>);

pub(crate) fn parse_filters(filters: Option<&Value>) -> BackroomResult<ParsedFilters> {
    let Some(filters) = filters else {
        return Ok((Vec::new(), Vec::new()));
    };
    let fields = filters
        .as_object()
        .ok_or_else(|| BackroomError::invalid_field("filters", "Must be an object of fields."))?;
    let mut conditions = Vec::new();
    let mut inputs = Vec::new();
    for (field, operators) in fields {
        let Some(operators) = operators.as_object() else {
            inputs.push((field.clone(), operators.clone()));
            continue;
        };
        if operators.is_empty() {
            conditions.push(enforce::Condition {
                field: field.clone(),
                op: None,
                value: Value::Null,
                explicit_op: true,
            });
        }
        conditions.extend(operators.iter().map(|(op, value)| enforce::Condition {
            field: field.clone(),
            op: Some(op.clone()),
            value: value.clone(),
            explicit_op: true,
        }));
    }
    Ok((conditions, inputs))
}
