//! Runtime capability discovery: component versions from `status/`, the current user
//! from `login/` (or `users/?username=` on older servers), and available endpoints/fields/enums from the live OpenAPI schema.

use super::client::{PulpClient, PulpError, Result};
use super::models::Status;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default)]
pub struct CurrentUser {
    pub href: String,
    pub username: String,
    pub is_staff: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    pub status: Option<Status>,
    pub versions: BTreeMap<String, String>,
    pub user: Option<CurrentUser>,
    /// OpenAPI paths relative to `api/v3/` (`upstream-pulps/`, `{upstream_pulp_href}replicate/`).
    pub paths: BTreeSet<String>,
    /// (path, method) of each operation, the path as in `paths`: `("{task_group_href}", "patch")`.
    pub operations: BTreeSet<(String, String)>,
    /// `operationId`s: `repositories_rpm_rpm_list_roles` is `{rpm_rpm_repository_href}list_roles/`.
    pub operation_ids: BTreeSet<String>,
    /// Schema name -> property names (request and response schemas).
    pub schemas: BTreeMap<String, BTreeSet<String>>,
    /// Schema name -> its `required` property names.
    pub required: BTreeMap<String, BTreeSet<String>>,
    pub enums: BTreeMap<String, Vec<String>>,
    /// (schema, property) -> name of the schema that the property's `$ref` points to.
    pub refs: BTreeMap<(String, String), String>,
    pub openapi_error: Option<String>,
}

/// Capabilities a screen or workflow may require.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Rpm,
    File,
    Deb,
    RpmCopy,
    DebCopy,
    ChunkedUpload,
    NativeReplication,
    ReplicationPolicy,
    Users,
    Roles,
    TaskGroupCancel,
    PulpExport,
    FilesystemExport,
    PulpImport,
    TaskDelete,
    TaskPurge,
    Workers,
    TaskGroups,
    ContentGuards,
    TaskSchedules,
    Domains,
    Artifacts,
    AccessPolicies,
}

impl Feature {
    fn describe(self) -> &'static str {
        match self {
            Feature::Rpm => "pulp_rpm plugin",
            Feature::File => "pulp_file plugin",
            Feature::Deb => "pulp_deb plugin",
            Feature::RpmCopy => "RPM copy API (rpm/copy/)",
            Feature::DebCopy => "Deb copy API (deb/copy/)",
            Feature::ChunkedUpload => "chunked uploads API (uploads/)",
            Feature::NativeReplication => "Upstream Pulp replication (upstream-pulps/, pulpcore >= 3.23, tech preview)",
            Feature::ReplicationPolicy => "Upstream Pulp `policy` field",
            Feature::Users => "users API",
            Feature::Roles => "roles API",
            Feature::TaskGroupCancel => "task group cancel (PATCH on a task group)",
            Feature::PulpExport => "Pulp export (exporters/core/pulp/)",
            Feature::FilesystemExport => "filesystem export (exporters/core/filesystem/)",
            Feature::PulpImport => "Pulp import (importers/core/pulp/, import-check/)",
            Feature::TaskDelete => "task delete (DELETE on a task)",
            Feature::TaskPurge => "task purge (tasks/purge/)",
            Feature::Workers => "workers API (workers/)",
            Feature::TaskGroups => "task groups API (task-groups/)",
            Feature::ContentGuards => "content guards API (contentguards/, distributions/)",
            Feature::TaskSchedules => "task schedules API (task-schedules/)",
            Feature::Domains => "domains (domains/, with DOMAIN_ENABLED on the server)",
            Feature::Artifacts => "artifacts API (artifacts/)",
            Feature::AccessPolicies => "access policies API (access_policies/)",
        }
    }
}

/// `repositories/rpm/rpm` of `/pulp/<domain>/api/v3/repositories/rpm/rpm/<id>/`.
pub fn collection(href: &str) -> &str {
    let rel = href.split_once("api/v3/").map_or(href, |(_, r)| r);
    rel.trim_end_matches('/').rsplit_once('/').map_or("", |(c, _)| c)
}

pub fn parse_version(v: &str) -> (u64, u64, u64) {
    let mut it = v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// The user that the server authenticates `c` as: `login/`, or on older servers without it the Basic-auth user found in
/// `users/`. `None` when that is not readable (no permission to read users, or no users API).
pub async fn current_user(c: &PulpClient) -> Result<Option<CurrentUser>> {
    let user_of = |v: &Value| CurrentUser {
        href: v["pulp_href"].as_str().unwrap_or_default().into(),
        username: v["username"].as_str().unwrap_or_default().into(),
        is_staff: v["is_staff"].as_bool(),
    };
    match c.get::<Value>(&c.api("login/"), &[]).await {
        Ok(v) => Ok(Some(user_of(&v))),
        // Older pulpcore has no login endpoint: look up the Basic-auth user by name.
        Err(e) if e.status() == Some(404) => {
            let Some(name) = c.username() else { return Ok(None) };
            match c.list::<Value>(&c.api("users/"), &[("username", name.into())]).await {
                Ok(page) => Ok(page.results.iter().find(|v| v["username"] == name).map(user_of)),
                Err(e) if matches!(e.status(), Some(403 | 404)) => Ok(None), // no permission to read users, or no users API
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    }
}

impl Capabilities {
    pub async fn detect(c: &PulpClient) -> Result<Self> {
        let mut caps = Capabilities::default();
        caps.set_status(c.get(&c.api("status/"), &[]).await?);
        // Anonymous status works without credentials; login/ proves them.
        caps.user = current_user(c).await?;
        if let Some(u) = caps.user.as_mut().filter(|u| u.is_staff.is_none()) {
            // Staff flag is only visible to users allowed to read their own user object.
            if let Ok(v) = c.get::<Value>(&u.href, &[("fields", "is_staff".into())]).await {
                u.is_staff = v["is_staff"].as_bool();
            }
        }
        match c.get::<Value>(&c.docs_href(), &[]).await {
            Ok(doc) => caps.load_openapi(&doc),
            Err(e) => caps.openapi_error = Some(e.to_string()),
        }
        Ok(caps)
    }

    /// The `status/` answer and the component versions it lists.
    pub fn set_status(&mut self, status: Status) {
        self.versions = status.versions.iter().map(|v| (v.component.clone(), v.version.clone())).collect();
        self.status = Some(status);
    }

    pub fn load_openapi(&mut self, doc: &Value) {
        if let Some(paths) = doc["paths"].as_object() {
            for (p, item) in paths {
                let rel = p.rsplit_once("api/v3/").map(|(_, r)| r.to_string()).unwrap_or_else(|| p.clone());
                self.operations.extend(item.as_object().into_iter().flat_map(|o| o.keys()).map(|m| (rel.clone(), m.clone())));
                let ids = item.as_object().into_iter().flat_map(|o| o.values()).filter_map(|op| op["operationId"].as_str());
                self.operation_ids.extend(ids.map(String::from));
                self.paths.insert(rel);
            }
        }
        if let Some(schemas) = doc["components"]["schemas"].as_object() {
            for (name, s) in schemas {
                if let Some(props) = s["properties"].as_object() {
                    self.schemas.insert(name.clone(), props.keys().cloned().collect());
                    let required = s["required"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_string));
                    self.required.insert(name.clone(), required.collect());
                    for (prop, p) in props {
                        // drf-spectacular puts a reference with its own description in `allOf`, an array one in `items`.
                        if let Some(r) = p["$ref"].as_str().or(p["allOf"][0]["$ref"].as_str()).or(p["items"]["$ref"].as_str()) {
                            self.refs.insert((name.clone(), prop.clone()), r.trim_start_matches("#/components/schemas/").into());
                        }
                    }
                }
                if let Some(e) = s["enum"].as_array() {
                    self.enums.insert(name.clone(), e.iter().filter_map(|x| x.as_str().map(str::to_string)).collect());
                }
            }
        }
    }

    pub fn version(&self, component: &str) -> Option<(u64, u64, u64)> {
        self.versions.get(component).map(|v| parse_version(v))
    }
    pub fn at_least(&self, component: &str, min: (u64, u64, u64)) -> bool {
        self.version(component).is_some_and(|v| v >= min)
    }
    /// Whether `reclaim_space` keeps the files of units that another repository has: pulpcore 3.126.0, and its
    /// backports. An unknown version is "no", so that the confirm warns about those files.
    pub fn reclaim_keeps_shared(&self) -> bool {
        match self.version("core") {
            Some((3, 85, patch)) => patch >= 39,
            Some((3, 105, patch)) => patch >= 30,
            Some((3, 118, patch)) => patch >= 10,
            _ => self.at_least("core", (3, 126, 0)),
        }
    }
    /// Unknown (no OpenAPI) is treated as "present"; the server then gives the final answer.
    pub fn has_endpoint(&self, rel: &str) -> bool {
        self.paths.is_empty() || self.paths.contains(rel)
    }
    /// `has_endpoint` for one method of the path (`patch`); unknown is "present" too.
    pub fn has_operation(&self, rel: &str, method: &str) -> bool {
        self.paths.is_empty() || self.operations.contains(&(rel.to_string(), method.to_string()))
    }
    /// Whether the object at `href` has `list_roles/`, `add_role/`, `remove_role/` and `my_permissions/` (pulpcore
    /// `RolesMixin`): the detail path is a template (`{rpm_rpm_repository_href}`), so look up the operation id that
    /// its collection gives. Unknown is "present".
    pub fn has_object_roles(&self, href: &str) -> bool {
        self.paths.is_empty() || self.operation_ids.contains(&format!("{}_list_roles", collection(href).replace(['/', '-'], "_")))
    }
    pub fn has_field(&self, schema: &str, field: &str) -> bool {
        self.schemas.is_empty() || self.schemas.get(schema).is_some_and(|s| s.contains(field))
    }
    pub fn enum_values(&self, name: &str) -> Option<&[String]> {
        self.enums.get(name).map(Vec::as_slice)
    }
    /// Values of the enum that property `field` of `schema` refers to. Use it when the enum name is
    /// generated (`Policy692Enum`): such a name can change between versions, the property does not.
    pub fn field_enum(&self, schema: &str, field: &str) -> Option<&[String]> {
        self.refs.get(&(schema.to_string(), field.to_string())).and_then(|n| self.enum_values(n))
    }

    pub fn supports(&self, f: Feature) -> bool {
        match f {
            Feature::Rpm => self.versions.contains_key("rpm"),
            Feature::File => self.versions.contains_key("file"),
            Feature::Deb => self.versions.contains_key("deb"),
            Feature::RpmCopy => self.versions.contains_key("rpm") && self.has_endpoint("rpm/copy/"),
            Feature::DebCopy => self.versions.contains_key("deb") && self.has_endpoint("deb/copy/"),
            Feature::ChunkedUpload => self.has_endpoint("uploads/") && self.has_endpoint("{upload_href}"),
            Feature::NativeReplication => {
                self.at_least("core", (3, 23, 0))
                    && self.has_endpoint("upstream-pulps/")
                    && self.has_endpoint("{upstream_pulp_href}replicate/")
            }
            Feature::ReplicationPolicy => self.supports(Feature::NativeReplication) && self.has_field("UpstreamPulp", "policy"),
            Feature::Users => self.has_endpoint("users/"),
            Feature::Roles => self.has_endpoint("roles/"),
            Feature::TaskGroupCancel => self.has_operation("{task_group_href}", "patch"),
            Feature::PulpExport => self.has_endpoint("exporters/core/pulp/"),
            Feature::FilesystemExport => self.has_endpoint("exporters/core/filesystem/"),
            Feature::PulpImport => self.has_endpoint("importers/core/pulp/") && self.has_endpoint("importers/core/pulp/import-check/"),
            Feature::TaskDelete => self.has_operation("{task_href}", "delete"),
            Feature::TaskPurge => self.has_endpoint("tasks/purge/"),
            Feature::Workers => self.has_endpoint("workers/"),
            Feature::TaskGroups => self.has_endpoint("task-groups/"),
            // The screen lists the distributions that use each guard: `distributions/` has no guard filter.
            Feature::ContentGuards => self.has_endpoint("contentguards/") && self.has_endpoint("distributions/"),
            Feature::TaskSchedules => self.has_endpoint("task-schedules/"),
            // Without DOMAIN_ENABLED, `domains/` lists only the default domain and no URL serves another one.
            Feature::Domains => self.status.as_ref().and_then(|s| s.domain_enabled) == Some(true) && self.has_endpoint("domains/"),
            Feature::Artifacts => self.has_endpoint("artifacts/"),
            Feature::AccessPolicies => self.has_endpoint("access_policies/"),
        }
    }

    pub fn require(&self, f: Feature) -> Result<()> {
        if self.supports(f) { Ok(()) } else { Err(PulpError::Unsupported(f.describe().into())) }
    }

    /// `content_origin + content_path_prefix` from status (where distributions are served). Without CONTENT_ORIGIN
    /// (`null`) the content app is on the server of `c` (`PulpClient::content_url`).
    pub fn content_base(&self, c: &PulpClient) -> Option<String> {
        let cs = self.status.as_ref()?.content_settings.as_ref()?;
        let origin = cs["content_origin"].as_str().unwrap_or_default().trim_end_matches('/');
        Some(c.content_url(&format!("{origin}{}", cs["content_path_prefix"].as_str()?)))
    }

    pub fn summary_lines(&self) -> Vec<String> {
        let mut out = vec![];
        for (k, v) in &self.versions {
            out.push(format!("{k:<14} {v}"));
        }
        if let Some(e) = &self.openapi_error {
            out.push(format!("OpenAPI schema unavailable ({e}); feature checks are optimistic"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reclaim_keeps_shared_files_from_3_126_and_in_the_backports() {
        let keeps = |v: &str| {
            let mut c = Capabilities::default();
            c.versions.insert("core".into(), v.into());
            c.reclaim_keeps_shared()
        };
        for v in ["3.85.39", "3.105.30", "3.118.10", "3.126.0", "3.127.0", "4.0.0"] {
            assert!(keeps(v), "{v}");
        }
        for v in ["3.63.52", "3.85.38", "3.95.3", "3.105.29", "3.118.9", "3.123.1", "3.125.3"] {
            assert!(!keeps(v), "{v}");
        }
        assert!(!Capabilities::default().reclaim_keeps_shared(), "unknown version: warn");
    }

    #[test]
    fn versions_and_features() {
        let mut c = Capabilities::default();
        c.versions.insert("core".into(), "3.22.4".into());
        c.versions.insert("rpm".into(), "3.19.0".into());
        assert_eq!(parse_version("3.123.0.dev"), (3, 123, 0));
        assert!(c.at_least("core", (3, 22, 0)));
        assert!(!c.supports(Feature::NativeReplication));
        assert!(c.supports(Feature::Rpm));
        assert!(!c.supports(Feature::File));
        assert!(c.require(Feature::File).is_err());
        assert_eq!(c.require(Feature::Deb).unwrap_err().to_string(), "not supported by this server: pulp_deb plugin");
        c.versions.insert("deb".into(), "3.8.0".into());
        assert!(c.supports(Feature::Deb));
        assert!(c.supports(Feature::DebCopy), "no OpenAPI: optimistic");
        c.versions.insert("core".into(), "3.40.0".into());
        c.load_openapi(&json!({
            "paths": {"/pulp/api/v3/upstream-pulps/": {}, "{upstream_pulp_href}replicate/": {}, "/pulp/{pulp_domain}/api/v3/rpm/copy/": {},
                "{task_group_href}": {"get": {}, "patch": {}}},
            "components": {"schemas": {"UpstreamPulp": {"properties": {"name": {}}}, "SyncPolicyEnum": {"enum": ["additive", "mirror_complete"]}}}
        }));
        assert!(c.supports(Feature::NativeReplication));
        assert!(!c.supports(Feature::ReplicationPolicy));
        assert!(c.supports(Feature::RpmCopy));
        assert!(c.supports(Feature::TaskGroupCancel) && !c.has_operation("{task_group_href}", "delete"));
        assert_eq!(c.require(Feature::DebCopy).unwrap_err().to_string(), "not supported by this server: Deb copy API (deb/copy/)");
        c.paths.insert("deb/copy/".into());
        assert!(c.supports(Feature::DebCopy));
        c.versions.remove("deb");
        assert!(!c.supports(Feature::DebCopy), "the plugin too");
        assert!(!c.supports(Feature::Users));
        assert_eq!(c.enum_values("SyncPolicyEnum").unwrap().len(), 2);
    }

    #[test]
    fn object_roles_follow_the_operation_ids_of_the_collection() {
        let mut c = Capabilities::default();
        assert!(c.has_object_roles("/pulp/api/v3/contentguards/certguard/x509/1/"), "no OpenAPI: optimistic");
        c.load_openapi(&json!({ "paths": {
            "{rpm_rpm_repository_href}list_roles/": { "get": { "operationId": "repositories_rpm_rpm_list_roles" } },
            "{task_schedule_href}list_roles/": { "get": { "operationId": "task_schedules_list_roles" } },
            "/pulp/api/v3/contentguards/certguard/x509/": { "get": { "operationId": "contentguards_certguard_x509_list" } } } }));
        assert!(c.has_object_roles("/pulp/api/v3/repositories/rpm/rpm/0190abcd/"));
        assert!(c.has_object_roles("/pulp/edge/api/v3/repositories/rpm/rpm/0190abcd/"), "in a domain");
        assert!(c.has_object_roles("/pulp/api/v3/task-schedules/0190abcd/"), "- is _ in an operation id");
        assert!(!c.has_object_roles("/pulp/api/v3/contentguards/certguard/x509/1/"), "x509 guards have no roles");
        assert!(!c.has_object_roles("/pulp/api/v3/repositories/rpm/rpm/0190abcd/versions/1/"));
        assert_eq!(collection("/pulp/api/v3/contentguards/certguard/x509/1/"), "contentguards/certguard/x509");
    }

    #[test]
    fn field_enum_follows_the_ref_of_the_property() {
        let mut c = Capabilities::default();
        c.load_openapi(&json!({ "components": { "schemas": {
            "UpstreamPulp": { "properties": { "policy": { "$ref": "#/components/schemas/PolicyE1fEnum" }, "name": { "type": "string" } } },
            "rpm.RpmRemote": { "properties": { "policy": { "allOf": [{ "$ref": "#/components/schemas/Policy0a2Enum" }] } } },
            "RpmRepositorySyncURL": { "properties": { "skip_types": { "type": "array", "items": { "$ref": "#/components/schemas/SkipTypes9c8Enum" } } } },
            "SkipTypes9c8Enum": { "enum": ["srpm", "treeinfo"] },
            "PolicyE1fEnum": { "enum": ["all", "labeled", "nodelete"] },
            "Policy0a2Enum": { "enum": ["immediate", "on_demand", "streamed"] }
        } } }));
        assert_eq!(c.field_enum("UpstreamPulp", "policy").unwrap(), ["all", "labeled", "nodelete"]);
        assert_eq!(c.field_enum("rpm.RpmRemote", "policy").unwrap(), ["immediate", "on_demand", "streamed"]);
        assert_eq!(c.field_enum("RpmRepositorySyncURL", "skip_types").unwrap(), ["srpm", "treeinfo"]);
        assert_eq!(c.field_enum("UpstreamPulp", "name"), None);
    }
}
