use serde_json::Value;

/// The settings of a confined worker: `rules` are refused, and so are file writes outside its working directories.
pub fn apply(settings: String, rules: Option<&[String]>) -> serde_json::Result<String> {
    let Some(rules) = rules else { return Ok(settings) };
    let mut value: Value = serde_json::from_str(&settings)?;
    let mut deny: Vec<Value> = serde_json::from_value(value["permissions"]["deny"].take())?;
    deny.extend(rules.iter().cloned().map(Value::from));
    value["permissions"]["deny"] = deny.into();
    value["permissions"]["blockWritesOutsideWorkingDirectories"] = true.into();
    Ok(value.to_string())
}
