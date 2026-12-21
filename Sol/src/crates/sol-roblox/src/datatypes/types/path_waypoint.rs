use core::fmt;

use glam::Vec3;
use mlua::prelude::*;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, enum_item_to_lua, EnumItem, Vector3};

/**
    An implementation of the [PathWaypoint](https://create.roblox.com/docs/reference/engine/datatypes/PathWaypoint) Roblox datatype.

    This implements all documented properties, methods & constructors of the `PathWaypoint` class as of December 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct PathWaypoint {
    pub(crate) position: Vector3,
    pub(crate) action: EnumItem,
    pub(crate) label: String,
}

impl LuaExportsTable for PathWaypoint {
    const EXPORT_NAME: &'static str = "PathWaypoint";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let path_waypoint_new = |_: &Lua, (position, action, label): (
            Option<LuaUserDataRef<Vector3>>,
            Option<LuaUserDataRef<EnumItem>>,
            Option<String>,
        )| {
            let action = match action {
                None => EnumItem::from_enum_name_and_name("PathWaypointAction", "Walk")
                    .expect("PathWaypointAction.Walk must exist"),
                Some(item) => {
                    if item.parent.desc.name != "PathWaypointAction" {
                        return Err(LuaError::RuntimeError(
                            "PathWaypoint.new second argument must be PathWaypointAction"
                                .to_string(),
                        ));
                    }
                    item.clone()
                }
            };
            Ok(PathWaypoint {
                position: position.map(|p| *p).unwrap_or(Vector3(Vec3::ZERO)),
                action,
                label: label.unwrap_or_default(),
            })
        };

        TableBuilder::new(lua)?
            .with_function("new", path_waypoint_new)?
            .build_readonly()
    }
}

impl LuaUserData for PathWaypoint {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Position", |_, this| Ok(this.position));
        fields.add_field_method_get("Action", |lua, this| {
            enum_item_to_lua(lua, this.action.clone())
        });
        fields.add_field_method_get("Label", |_, this| Ok(this.label.clone()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for PathWaypoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // UNPINNED: not recoverable from the client binary. Field labels and
        // braces follow the pinned `Path2DControlPoint` format.
        write!(
            f,
            "PathWaypoint {{ Position = {}, Action = {}, Label = {} }}",
            self.position, self.action.name, self.label
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waypoint(action: &str, label: &str) -> PathWaypoint {
        PathWaypoint {
            position: Vector3(Vec3::new(1.0, 2.0, 3.0)),
            action: EnumItem::from_enum_name_and_name("PathWaypointAction", action)
                .expect("missing PathWaypointAction item"),
            label: label.to_string(),
        }
    }

    #[test]
    fn fields_roundtrip() {
        let w = waypoint("Jump", "goal");
        assert_eq!(w.position, Vector3(Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(w.action.name, "Jump");
        assert_eq!(w.label, "goal");
    }

    #[test]
    fn equality_is_by_value() {
        assert_eq!(waypoint("Walk", ""), waypoint("Walk", ""));
        assert_ne!(waypoint("Walk", ""), waypoint("Jump", ""));
        assert_ne!(waypoint("Walk", ""), waypoint("Walk", "x"));
    }

    #[test]
    fn display_is_stable() {
        assert_eq!(
            waypoint("Walk", "").to_string(),
            "PathWaypoint { Position = 1, 2, 3, Action = Walk, Label =  }"
        );
    }
}
