//! The parameters of `printer.objects.subscribe`. Every source adds its objects; only those Klipper lists are kept.

use serde_json::{Map, Value, json};

pub(in crate::sources) struct Subscription<'a> {
    available: &'a [String],
    objects: Map<String, Value>,
}

impl<'a> Subscription<'a> {
    pub(in crate::sources) fn new(available: &'a [String]) -> Self {
        Self { available, objects: Map::new() }
    }

    /// Whether the printer has the object.
    pub(in crate::sources) fn has(&self, name: &str) -> bool {
        self.available.iter().any(|candidate| candidate == name)
    }

    /// Subscribes `name` with `fields`, or with all fields for `None`, if the printer has the object.
    /// Adding an object twice (`z_thermal_adjust` for the Z offset and as a sensor) subscribes both sets of fields.
    pub(in crate::sources) fn add(&mut self, name: &str, fields: Option<&[&str]>) {
        if self.has(name) {
            let fields = fields.map_or(Value::Null, |fields| json!(fields));
            match self.objects.get_mut(name) {
                Some(existing) => merge_fields(existing, fields),
                None => {
                    self.objects.insert(name.to_owned(), fields);
                }
            }
        }
    }

    /// Like [`Self::add`] for an object whose name comes from the configuration (`gcode_macro <NAME>`): Klipper lists it
    /// as written there, in any case.
    pub(in crate::sources) fn add_any_case(&mut self, name: &str, fields: Option<&[&str]>) {
        if let Some(listed) = self.available.iter().find(|candidate| candidate.eq_ignore_ascii_case(name)) {
            self.add(listed, fields);
        }
    }

    /// Subscribes every object the printer lists under `prefix` (the sections `[tool <name>]`, say) with `fields`.
    pub(in crate::sources) fn add_each(&mut self, prefix: &str, fields: Option<&[&str]>) {
        for name in self.available.iter().filter(|candidate| candidate.starts_with(prefix)) {
            self.objects.insert(name.clone(), fields.map_or(Value::Null, |fields| json!(fields)));
        }
    }

    pub(in crate::sources) fn into_parameters(self) -> Value {
        json!({ "objects": self.objects })
    }
}

/// Both field lists together; `null` (all fields) wins.
fn merge_fields(existing: &mut Value, added: Value) {
    match (existing.as_array_mut(), added) {
        (Some(fields), Value::Array(added)) => {
            for field in added {
                if !fields.contains(&field) {
                    fields.push(field);
                }
            }
        }
        (Some(_), Value::Null) => *existing = Value::Null,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_added_twice_gets_both_sets_of_fields() {
        let available = ["z_thermal_adjust".to_owned(), "toolhead".to_owned()];
        let mut subscription = Subscription::new(&available);
        subscription.add("z_thermal_adjust", Some(&["enabled"]));
        subscription.add("z_thermal_adjust", Some(&["enabled", "temperature"]));
        subscription.add("toolhead", Some(&["position"]));
        subscription.add("toolhead", None);
        let objects = &subscription.into_parameters()["objects"];
        assert_eq!(objects["z_thermal_adjust"], json!(["enabled", "temperature"]));
        assert_eq!(objects["toolhead"], Value::Null);
    }
}
