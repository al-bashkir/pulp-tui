//! Option loading for picker fields (the popup itself is drawn in `view.rs`).

use super::app::{Ctx, unavailable};
use super::form::{PickItem, Source};
use super::kinds::short;
use super::kinds_container::ContainerPick;
use crate::pulp::container::{DistKind, RepoKind};
use crate::pulp::{Capabilities, Feature, RepoType};
use anyhow::{anyhow, bail};
use serde_json::Value;

const CAP: usize = 20_000;
const NAME_HREF: &str = "name,pulp_href";
/// A Content View snapshot is marked by its label, so the exporter picker reads the labels too.
const EXPORT_FIELDS: &str = "name,pulp_href,pulp_labels";

/// One collection to list: path, `fields` query, label field, value field, note.
type Spec = (&'static str, &'static str, &'static str, &'static str, &'static str);

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

/// Options of a picker. `role` is the current value of the form's `role` field (used by `RoleObjects` only).
pub async fn load_options(ctx: &Ctx, source: &Source, role: &str) -> anyhow::Result<Vec<PickItem>> {
    let specs = match source {
        Source::RoleObjects => return role_objects(ctx, role).await,
        Source::ContentViews => return content_views(ctx).await,
        _ => plugin_specs(&ctx.caps, source).unwrap_or_else(|| core_specs(source)),
    };
    let mut out = vec![];
    for (path, fields, label, value, note) in specs {
        let mut query = vec![("fields", fields.to_string()), ("ordering", label.to_string())];
        if matches!(source, Source::Repos(None)) {
            query.push(("pulp_label_select", format!("!{}", crate::cv::LABEL_CV))); // a snapshot is never a source
        }
        let rows: Vec<Value> = ctx.client.list_all(&ctx.client.api(path), &query, CAP).await?;
        out.extend(rows.iter().map(|r| PickItem { label: snapshot_marked(text(r, label), r), value: text(r, value), note: note.into() }));
    }
    Ok(out)
}

/// The collections of a source of plugin objects; None for another source.
fn plugin_specs(caps: &Capabilities, source: &Source) -> Option<Vec<Spec>> {
    Some(match source {
        Source::Repos(Some(t)) => vec![(t.repositories(), NAME_HREF, "name", "name", "")],
        Source::Repos(None) => repo_specs(caps, NAME_HREF),
        Source::ExportRepos { container } => {
            let more = container_specs(caps, ContainerPick::Repos).into_iter().filter(|_| *container);
            repo_specs(caps, EXPORT_FIELDS).into_iter().chain(more.map(|s| (s.0, EXPORT_FIELDS, s.2, s.3, s.4))).collect()
        }
        Source::Remotes(t) => vec![(t.remotes(), NAME_HREF, "name", "name", "")],
        Source::SyncRemotes(t) => sync_remotes(caps, *t).into_iter().map(|(path, note)| (path, NAME_HREF, "name", "name", note)).collect(),
        Source::Distributions(t) => vec![(t.distributions(), NAME_HREF, "name", "name", "")],
        Source::Container(p) => container_specs(caps, *p),
        _ => return None,
    })
}

/// The repository collections of the RPM, File and Deb plugins. A server may lack one of the plugins: list only what it
/// has installed (status, which needs no OpenAPI) and what its API offers.
fn repo_specs(caps: &Capabilities, fields: &'static str) -> Vec<Spec> {
    let present = RepoType::ALL.into_iter().filter(|t| caps.supports(t.feature()) && caps.has_endpoint(t.repositories()));
    present.map(|t| (t.repositories(), fields, "name", "pulp_href", t.component())).collect()
}

/// The collections of a container picker, when the server has the plugin and the endpoint.
fn container_specs(caps: &Capabilities, p: ContainerPick) -> Vec<Spec> {
    let by_name = |path, note| (path, NAME_HREF, "name", "pulp_href", note);
    let all = match p {
        ContainerPick::Repos => {
            vec![by_name(RepoKind::Sync.collection(), "container"), by_name(RepoKind::Push.collection(), "container push")]
        }
        ContainerPick::Remotes(k) => vec![by_name(k.collection(), "")],
        ContainerPick::Distributions => vec![by_name(DistKind::Container.collection(), "")],
    };
    all.into_iter().filter(|s| caps.supports(Feature::Container) && caps.has_endpoint(s.0)).collect()
}

/// The collection of a source of pulpcore objects.
fn core_specs(source: &Source) -> Vec<Spec> {
    match source {
        Source::ContentGuards => vec![("contentguards/", NAME_HREF, "name", "pulp_href", "")],
        Source::SigningServices => vec![("signing-services/", NAME_HREF, "name", "pulp_href", "")],
        Source::Roles => vec![("roles/", "name", "name", "name", "")],
        Source::Users => vec![("users/", "username", "username", "username", "")],
        Source::Groups => vec![("groups/", "name", "name", "name", "")],
        // The role form shows a Domain field only when the server has domains enabled.
        Source::Domains => vec![("domains/", NAME_HREF, "name", "pulp_href", "")],
        // No `_`: a new source is a compile error here.
        Source::Repos(_)
        | Source::ExportRepos { .. }
        | Source::Remotes(_)
        | Source::SyncRemotes(_)
        | Source::Distributions(_)
        | Source::Container(_)
        | Source::RoleObjects
        | Source::ContentViews => vec![],
    }
}

/// `label` of a Content View snapshot (a row read with its `pulp_labels`) names the view.
fn snapshot_marked(label: String, row: &Value) -> String {
    match row["pulp_labels"][crate::cv::LABEL_CV].as_str() {
        Some(view) => format!("{label} (snapshot of Content View {view})"),
        None => label,
    }
}

/// Collections (and picker notes) of the remotes that a repository of `t` syncs from: the plugin's own, and its second
/// type where the server has it. Pulp remote names are unique across all types.
pub fn sync_remotes(caps: &Capabilities, t: RepoType) -> Vec<(&'static str, &'static str)> {
    let alt = t.alt_remote().filter(|(_, path, _)| caps.has_endpoint(path)).map(|(label, path, _)| (path, label));
    [(t.remotes(), "")].into_iter().chain(alt).collect()
}

/// The views a composite can use as components: not composites themselves.
async fn content_views(ctx: &Ctx) -> anyhow::Result<Vec<PickItem>> {
    let st = ctx.cv_store.as_ref().map_err(|e| unavailable(e.clone()))?;
    let views = st.content_views(&ctx.scope).await?;
    Ok(views
        .into_iter()
        .filter(|v| !v.composite)
        .map(|v| PickItem { label: v.name, value: v.id.to_string(), note: String::new() })
        .collect())
}

/// Objects of the one type a role grants permissions on (for the object-level role forms).
async fn role_objects(ctx: &Ctx, role: &str) -> anyhow::Result<Vec<PickItem>> {
    let unknown = || anyhow!("role {role} covers no single known object type; type the href");
    if role.is_empty() {
        bail!("pick a role first");
    }
    let roles: Vec<Value> = ctx.client.list_all(&ctx.client.api("roles/"), &[("name", role.to_string())], 100).await?;
    let permissions: Vec<String> = roles.first().and_then(|r| serde_json::from_value(r["permissions"].clone()).ok()).unwrap_or_default();
    let path = role_collection(&permissions).ok_or_else(unknown)?;
    // Pulp drops unknown names in `fields`: a publication (no `name`) still returns its `pulp_href`.
    let rows: Vec<Value> = ctx.client.list_all(&ctx.client.api(path), &[("fields", NAME_HREF.into())], CAP).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let href = text(r, "pulp_href");
            let name = text(r, "name");
            PickItem { label: if name.is_empty() { short(&href) } else { name }, value: href, note: String::new() }
        })
        .collect())
}

/// Known models: app label, model name (in permission codenames), collection.
const MODELS: [(&str, &str, &str); 20] = [
    ("rpm", "rpmrepository", "repositories/rpm/rpm/"),
    ("rpm", "rpmremote", "remotes/rpm/rpm/"),
    ("rpm", "rpmdistribution", "distributions/rpm/rpm/"),
    ("rpm", "rpmpublication", "publications/rpm/rpm/"),
    ("file", "filerepository", "repositories/file/file/"),
    ("file", "fileremote", "remotes/file/file/"),
    ("file", "filedistribution", "distributions/file/file/"),
    ("file", "filepublication", "publications/file/file/"),
    ("deb", "aptrepository", "repositories/deb/apt/"),
    ("deb", "aptremote", "remotes/deb/apt/"),
    ("deb", "aptdistribution", "distributions/deb/apt/"),
    ("deb", "aptpublication", "publications/deb/apt/"),
    ("container", "containerrepository", "repositories/container/container/"),
    ("container", "containerpushrepository", "repositories/container/container-push/"),
    ("container", "containerremote", "remotes/container/container/"),
    ("container", "containerpullthroughremote", "remotes/container/pull-through/"),
    ("container", "containerdistribution", "distributions/container/container/"),
    ("container", "containerpullthroughdistribution", "distributions/container/pull-through/"),
    ("container", "containernamespace", "pulp_container/namespaces/"),
    ("core", "group", "groups/"),
];

/// Collection of the single known model all `permissions` belong to. The codename only has to contain `_<model>`,
/// so `rpm.delete_rpmrepository_version` and `rpm.manage_roles_rpmrepository` count for `rpmrepository`,
/// while `core.view_taskgroup` does not count for `group`.
pub fn role_collection(permissions: &[String]) -> Option<&'static str> {
    let mut found = permissions.iter().map(|p| {
        let (app, codename) = p.split_once('.')?;
        MODELS.iter().find(|(a, model, _)| *a == app && codename.contains(&format!("_{model}"))).map(|m| m.2)
    });
    let first = found.next()??;
    found.all(|c| c == Some(first)).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AuthMethod, Config, Profile, Settings};
    use crate::pulp::{Capabilities, PulpClient};
    use crate::store::Store;
    use crate::tui::app::{App, Conn};
    use serde_json::json;
    use std::sync::Arc;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn container_pickers_list_the_hrefs_of_their_collections() {
        use crate::pulp::container::{DistKind, RemoteKind, RepoKind};
        use crate::tui::kinds_container::ContainerPick as P;
        let mut caps = Capabilities::default();
        caps.versions.insert("container".into(), "2.30.1".into());
        let repos = |k: RepoKind, note| (k.collection(), NAME_HREF, "name", "pulp_href", note);
        assert_eq!(container_specs(&caps, P::Repos), [repos(RepoKind::Sync, "container"), repos(RepoKind::Push, "container push")]);
        let remote = |k: RemoteKind| (k.collection(), NAME_HREF, "name", "pulp_href", "");
        assert_eq!(container_specs(&caps, P::Remotes(RemoteKind::PullThrough)), [remote(RemoteKind::PullThrough)]);
        let dist = (DistKind::Container.collection(), NAME_HREF, "name", "pulp_href", "");
        assert_eq!(container_specs(&caps, P::Distributions), [dist]);
        let source = Source::Container(P::Repos);
        assert_eq!(plugin_specs(&caps, &source).map(|s| s.len()), Some(2));
        assert!(core_specs(&source).is_empty());
        assert!(plugin_specs(&caps, &Source::Repos(None)).unwrap().is_empty(), "no container repository reaches the Content View picker");
        let none = Capabilities::default();
        assert!([P::Repos, P::Remotes(RemoteKind::Container), P::Distributions].into_iter().all(|p| container_specs(&none, p).is_empty()));
    }

    /// A Pulp export takes container repositories; a filesystem export (publications of RPM, File and Deb) and a Content
    /// View do not, so their pickers do not list them.
    #[test]
    fn the_pulp_export_picker_lists_container_repositories_and_the_filesystem_and_content_view_pickers_do_not() {
        let mut caps = Capabilities::default();
        caps.versions.insert("rpm".into(), "3.0".into());
        caps.versions.insert("container".into(), "2.30.1".into());
        let paths = |s: &Source| plugin_specs(&caps, s).unwrap().into_iter().map(|x| (x.0, x.4)).collect::<Vec<_>>();
        let pulp = Source::ExportRepos { container: true };
        let export = paths(&pulp);
        assert!(export.contains(&("repositories/container/container/", "container")), "{export:?}");
        assert!(export.contains(&("repositories/container/container-push/", "container push")), "{export:?}");
        assert!(export.contains(&("repositories/rpm/rpm/", "rpm")), "{export:?}");
        let fields: Vec<&str> = plugin_specs(&caps, &pulp).unwrap().into_iter().map(|x| x.1).collect();
        assert!(fields.iter().all(|f| *f == "name,pulp_href,pulp_labels"), "{fields:?}");
        assert_eq!(paths(&Source::ExportRepos { container: false }), [("repositories/rpm/rpm/", "rpm")]);
        assert!(paths(&Source::Repos(None)).iter().all(|(p, _)| !p.starts_with("repositories/container/")));
    }

    #[test]
    fn container_roles_resolve_to_their_collections() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let one = |codename: &str| role_collection(&p(&[codename]));
        assert_eq!(
            role_collection(&p(&["container.view_containerrepository", "container.sync_containerrepository"])),
            Some("repositories/container/container/")
        );
        assert_eq!(one("container.view_containerpushrepository"), Some("repositories/container/container-push/"));
        assert_eq!(one("container.view_containerremote"), Some("remotes/container/container/"));
        assert_eq!(one("container.view_containerpullthroughremote"), Some("remotes/container/pull-through/"));
        assert_eq!(one("container.view_containerdistribution"), Some("distributions/container/container/"));
        assert_eq!(one("container.view_containerpullthroughdistribution"), Some("distributions/container/pull-through/"));
        assert_eq!(one("container.view_containernamespace"), Some("pulp_container/namespaces/"));
        assert_eq!(
            role_collection(&p(&["container.view_containernamespace", "container.namespace_view_containerdistribution"])),
            None,
            "mixed: type the href"
        );
    }

    #[test]
    fn role_collection_maps_single_model() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(role_collection(&p(&["rpm.view_rpmrepository", "rpm.change_rpmrepository"])), Some("repositories/rpm/rpm/"));
        assert_eq!(role_collection(&p(&["file.view_filedistribution"])), Some("distributions/file/file/"));
        assert_eq!(role_collection(&p(&["core.view_group"])), Some("groups/"));
        assert_eq!(role_collection(&p(&["rpm.view_rpmrepository", "rpm.view_rpmremote"])), None);
        assert_eq!(role_collection(&p(&["core.view_task"])), None);
        assert_eq!(role_collection(&[]), None);
    }

    #[test]
    fn role_collection_handles_owner_roles() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let owner = p(&[
            "rpm.view_rpmrepository",
            "rpm.change_rpmrepository",
            "rpm.delete_rpmrepository",
            "rpm.delete_rpmrepository_version",
            "rpm.manage_roles_rpmrepository",
            "rpm.modify_content_rpmrepository",
            "rpm.repair_rpmrepository",
            "rpm.sync_rpmrepository",
        ]);
        assert_eq!(role_collection(&owner), Some("repositories/rpm/rpm/"));
        assert_eq!(
            role_collection(&p(&["file.view_filedistribution", "file.manage_roles_filedistribution"])),
            Some("distributions/file/file/")
        );
        assert_eq!(role_collection(&p(&["core.view_group", "core.manage_roles_group"])), Some("groups/"));
        assert_eq!(role_collection(&p(&["rpm.view_rpmrepository", "rpm.view_rpmremote"])), None);
        assert_eq!(role_collection(&p(&["file.view_rpmrepository"])), None);
        let deb_owner = p(&[
            "deb.change_aptrepository",
            "deb.delete_aptrepository",
            "deb.delete_aptrepository_version",
            "deb.manage_roles_aptrepository",
            "deb.modify_content_aptrepository",
            "deb.repair_aptrepository",
            "deb.sync_aptrepository",
            "deb.view_aptrepository",
        ]);
        assert_eq!(role_collection(&deb_owner), Some("repositories/deb/apt/"));
        assert_eq!(role_collection(&p(&["deb.view_aptremote"])), Some("remotes/deb/apt/"));
        assert_eq!(role_collection(&p(&["deb.view_aptdistribution"])), Some("distributions/deb/apt/"));
        assert_eq!(role_collection(&p(&["deb.view_aptpublication"])), Some("publications/deb/apt/"));
    }

    #[test]
    fn role_collection_ignores_models_that_only_end_alike() {
        assert_eq!(role_collection(&["core.view_taskgroup".to_string()]), None);
    }

    async fn ctx_for(server: &MockServer, caps: Capabilities) -> Ctx {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pw"), "s3cret").unwrap();
        let profile = Profile {
            url: server.uri(),
            auth: AuthMethod::Basic,
            username: Some("admin".into()),
            secret: Some(format!("file:{}", dir.path().join("pw").display())),
            timeout_secs: 5,
            ..Default::default()
        };
        let client = PulpClient::new("mock", &profile, &Settings::default()).unwrap();
        let st = Arc::new(Store::open_in_memory().await.unwrap());
        let mut app = App::new(Config::default(), "/dev/null".into(), st.clone(), Ok(st));
        app.conn = Some(Conn { client, caps: Arc::new(caps), scope: "mock".into() });
        app.ctx().unwrap()
    }

    #[tokio::test]
    async fn domains_list_hrefs_and_role_objects_need_a_role() {
        let server = MockServer::start().await;
        let ctx = ctx_for(&server, Capabilities::default()).await;
        let e = load_options(&ctx, &Source::RoleObjects, "").await.unwrap_err();
        assert_eq!(e.to_string(), "pick a role first");

        Mock::given(method("GET"))
            .and(path("/pulp/api/v3/domains/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1, "next": null, "results": [{ "name": "d1", "pulp_href": "/h/d1/" }]
            })))
            .mount(&server)
            .await;
        let items = load_options(&ctx, &Source::Domains, "").await.unwrap();
        assert_eq!(items.iter().map(|i| (i.label.as_str(), i.value.as_str())).collect::<Vec<_>>(), [("d1", "/h/d1/")]);
    }

    /// Each picker asks its collection and shows the label and value that its form sends.
    #[tokio::test]
    async fn each_picker_lists_its_collection() {
        let server = MockServer::start().await;
        let page = json!({ "count": 1, "next": null, "results": [{ "name": "n", "username": "u", "pulp_href": "/h/1/" }] });
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(page)).mount(&server).await;
        let ctx = ctx_for(&server, Capabilities::default()).await;
        let t = RepoType::Rpm;
        let mut seen = server.received_requests().await.unwrap().len();
        for (source, paths, shown) in [
            (Source::Repos(Some(t)), vec!["repositories/rpm/rpm/"], ("n", "n")),
            (Source::Remotes(t), vec!["remotes/rpm/rpm/"], ("n", "n")),
            (Source::SyncRemotes(t), vec!["remotes/rpm/rpm/", "remotes/rpm/uln/"], ("n", "n")),
            (Source::Distributions(t), vec!["distributions/rpm/rpm/"], ("n", "n")),
            (Source::ContentGuards, vec!["contentguards/"], ("n", "/h/1/")),
            (Source::SigningServices, vec!["signing-services/"], ("n", "/h/1/")),
            (Source::Roles, vec!["roles/"], ("n", "n")),
            (Source::Users, vec!["users/"], ("u", "u")),
            (Source::Groups, vec!["groups/"], ("n", "n")),
            (Source::Domains, vec!["domains/"], ("n", "/h/1/")),
        ] {
            let items = load_options(&ctx, &source, "").await.unwrap();
            let reqs = server.received_requests().await.unwrap();
            let asked: Vec<&str> = reqs[seen..].iter().map(|r| r.url.path().trim_start_matches("/pulp/api/v3/")).collect();
            seen = reqs.len();
            assert_eq!(asked, paths, "{source:?}");
            assert_eq!(items.len(), paths.len(), "{source:?}");
            assert!(items.iter().all(|i| (i.label.as_str(), i.value.as_str()) == shown), "{source:?}: {items:?}");
        }
    }

    #[tokio::test]
    async fn content_view_picker_lists_non_composite_views() {
        let server = MockServer::start().await;
        let ctx = ctx_for(&server, Capabilities::default()).await;
        let st = ctx.cv_store.clone().unwrap();
        let os = st.create_cv(&ctx.scope, "os", "").await.unwrap();
        st.create_composite(&ctx.scope, "rocky9", "").await.unwrap();
        st.create_cv("other", "elsewhere", "").await.unwrap();
        let items = load_options(&ctx, &Source::ContentViews, "").await.unwrap();
        assert_eq!(items.iter().map(|i| (i.label.as_str(), i.value.clone())).collect::<Vec<_>>(), [("os", os.to_string())]);
    }

    #[tokio::test]
    async fn content_view_picker_reports_an_unavailable_store() {
        let server = MockServer::start().await;
        let mut ctx = ctx_for(&server, Capabilities::default()).await;
        ctx.cv_store = Err("timeout".into());
        let e = load_options(&ctx, &Source::ContentViews, "").await.unwrap_err();
        assert_eq!(e.to_string(), "shared database unavailable: timeout");
    }

    #[tokio::test]
    async fn load_options_lists_rpm_file_and_deb_with_names_only() {
        let server = MockServer::start().await;
        for (kind, collection, name) in [("rpm", "rpm/rpm", "r1"), ("file", "file/file", "f1"), ("deb", "deb/apt", "d1")] {
            Mock::given(method("GET"))
                .and(path(format!("/pulp/api/v3/repositories/{collection}/")))
                .and(query_param("fields", "name,pulp_href"))
                .and(query_param("pulp_label_select", "!pulp_tui_cv"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "count": 1, "next": null, "results": [{ "name": name, "pulp_href": format!("/h/{kind}/") }]
                })))
                .mount(&server)
                .await;
        }
        let versions = |plugins: &[&str]| plugins.iter().map(|p| (p.to_string(), "1.0.0".to_string())).collect();
        let ctx = ctx_for(&server, Capabilities { versions: versions(&["rpm", "file", "deb"]), ..Default::default() }).await;

        let items = load_options(&ctx, &Source::Repos(None), "").await.unwrap();
        let got: Vec<_> = items.iter().map(|i| (i.label.as_str(), i.value.as_str(), i.note.as_str())).collect();
        assert_eq!(got, [("r1", "/h/rpm/", "rpm"), ("f1", "/h/file/", "file"), ("d1", "/h/deb/", "deb")]);
        // A server without pulp_deb is not asked for it: its API has no such collection.
        let caps = Capabilities {
            versions: versions(&["rpm", "file"]),
            paths: ["repositories/rpm/rpm/", "repositories/file/file/"].map(String::from).into(),
            ..Default::default()
        };
        let items = load_options(&ctx_for(&server, caps).await, &Source::Repos(None), "").await.unwrap();
        assert_eq!(items.iter().map(|i| i.note.as_str()).collect::<Vec<_>>(), ["rpm", "file"]);
    }

    #[tokio::test]
    async fn without_openapi_only_the_installed_plugins_are_listed() {
        let server = MockServer::start().await;
        for (kind, collection) in [("rpm", "rpm/rpm"), ("file", "file/file")] {
            Mock::given(method("GET"))
                .and(path(format!("/pulp/api/v3/repositories/{collection}/")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "count": 1, "next": null, "results": [{ "name": kind, "pulp_href": format!("/h/{kind}/") }]
                })))
                .mount(&server)
                .await;
        }
        // Empty `paths` = OpenAPI unavailable: every endpoint counts as present, so the status versions decide.
        let versions = [("rpm", "3.0.0"), ("file", "3.0.0")].map(|(p, v)| (p.to_string(), v.to_string())).into();
        let ctx = ctx_for(&server, Capabilities { versions, ..Default::default() }).await;
        assert!(ctx.caps.paths.is_empty());
        let items = load_options(&ctx, &Source::Repos(None), "").await.unwrap();
        assert_eq!(items.iter().map(|i| i.note.as_str()).collect::<Vec<_>>(), ["rpm", "file"]);
        let asked: Vec<_> = server.received_requests().await.unwrap().iter().map(|r| r.url.path().to_string()).collect();
        assert!(asked.iter().all(|p| !p.contains("/deb/")), "{asked:?}");
    }

    #[tokio::test]
    async fn role_objects_ask_only_for_name_and_href() {
        let server = MockServer::start().await;
        let page = |results: Value| ResponseTemplate::new(200).set_body_json(json!({ "count": 1, "next": null, "results": results }));
        Mock::given(method("GET"))
            .and(path("/pulp/api/v3/roles/"))
            .respond_with(page(json!([{ "name": "rpm.viewer", "permissions": ["rpm.view_rpmrepository"] }])))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/pulp/api/v3/repositories/rpm/rpm/"))
            .and(query_param("fields", "name,pulp_href"))
            .respond_with(page(json!([{ "name": "os", "pulp_href": "/h/os/" }])))
            .mount(&server)
            .await;
        let ctx = ctx_for(&server, Capabilities::default()).await;
        let items = load_options(&ctx, &Source::RoleObjects, "rpm.viewer").await.unwrap();
        assert_eq!(items.iter().map(|i| (i.label.as_str(), i.value.as_str())).collect::<Vec<_>>(), [("os", "/h/os/")]);
    }
}
