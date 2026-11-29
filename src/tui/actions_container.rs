//! pulp_container actions: the container screens and the container rows of the Versions screen.

use super::actions::{
    ap, caps, remote_fields, remote_policies, repo_body, retain_keep, retained_away, save_remote, served_by, submit, tuning_fields,
};
use super::app::{App, Ctx};
use super::form::{Field, FieldKind, Form, Source, format_labels};
use super::kinds::{Act, Kind, s};
use super::kinds_container::{ContainerPick, ContainerScreen};
use crate::pulp::Capabilities;
use crate::pulp::client::Page;
use crate::pulp::container::{self, ContentKind, DistKind, RemoteKind, RepoKind};
use crate::pulp::ops::version_number;
use serde_json::Value;

pub fn run(app: &mut App, screen: ContainerScreen, act: Act, item: Value) {
    match (screen, act) {
        // `app.last_repo` stays: it names RPM, File and Deb repositories only.
        (ContainerScreen::Repos(_), Act::Versions) => app.push(Kind::Versions(Some((s(&item, "pulp_href"), s(&item, "name"))))),
        (ContainerScreen::Repos(_), Act::Content) => match item["latest_version_href"].as_str() {
            Some(v) => open_tags(app, v.into()),
            None => app.error("repository has no versions"),
        },
        (ContainerScreen::Repos(kind), act) => repo_action(app, kind, act, item),
        (ContainerScreen::Remotes(kind), act) => remote_action(app, kind, act, item),
        _ => {}
    }
}

/// URL schemes of a registry.
const REGISTRY: &[&str] = &["http", "https"];

/// The form keys of the tag filters: `includes`/`excludes`, or `include_tags`/`exclude_tags` on a server whose
/// remote schema has no `includes` (pulp_container before 2.28).
fn tag_filter_keys(caps: Option<&Capabilities>, schema: &str) -> [&'static str; 2] {
    match caps.is_none_or(|c| c.has_field(schema, "includes")) {
        true => ["includes", "excludes"],
        false => ["include_tags", "exclude_tags"],
    }
}

/// Form fields of a remote: the common ones, the kind's own, then the tuning ones; `v` is the remote being edited
/// (`Null` on create). A field stays only when the server's schema has it; `labels` is `pulp_labels`, so it stays.
fn remote_form_fields(kind: RemoteKind, caps: Option<&Capabilities>, v: &Value) -> Vec<Field> {
    let schema = kind.schema();
    let [include, exclude] = tag_filter_keys(caps, schema);
    let tags = |k: &'static str, label: &str| {
        let names: Vec<&str> = v[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        Field::text(k, label).value(names.join(", ")).help("tags or digests, comma-separated, globs like v1.*; empty = all")
    };
    let mut fields = remote_fields(v, "registry URL, e.g. https://quay.io", remote_policies(caps, schema));
    if kind == RemoteKind::Container {
        fields.push(
            Field::text("upstream_name", "Upstream name")
                .required()
                .value(s(v, "upstream_name"))
                .help("image path upstream, e.g. podman/hello"),
        );
    }
    fields.extend([tags(include, "Includes"), tags(exclude, "Excludes")]);
    if kind == RemoteKind::Container {
        fields
            .push(Field::text("sigstore", "Sigstore").value(s(v, "sigstore")).help("URL of a sigstore with the signatures; empty = none"));
    }
    fields.extend(tuning_fields(v));
    fields.retain(|f| f.key == "labels" || caps.is_none_or(|c| c.has_field(schema, &f.key)));
    fields
}

fn remote_action(app: &mut App, kind: RemoteKind, act: Act, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    match act {
        Act::Create | Act::Edit => {
            let edit = act == Act::Edit;
            let fields = remote_form_fields(kind, caps(app).as_deref(), &if edit { item } else { Value::Null });
            let title = if edit { format!("Edit remote {name}") } else { format!("New {} remote", kind.label()) };
            app.form(Form::new(title, fields), move |app, f| save_remote(app, f, edit, href.clone(), kind.collection(), REGISTRY));
        }
        Act::Delete => app.job(format!("impact of deleting remote {name}"), move |ctx| async move {
            let lines = remote_delete_lines(&ctx, kind, &href, &name).await?;
            ap(move |app| {
                app.confirm_danger(format!("Delete remote {name}"), lines, &name.clone(), move |app| {
                    submit(app, format!("delete remote {name}"), move |c| async move { Ok(c.delete(&href).await?) })
                })
            })
        }),
        _ => {}
    }
}

/// The confirm lines of a remote delete: the repositories and the distributions that use the remote.
async fn remote_delete_lines(ctx: &Ctx, kind: RemoteKind, href: &str, name: &str) -> anyhow::Result<Vec<String>> {
    let c = &ctx.client;
    let names = |rows: &[Value]| rows.iter().map(|r| s(r, "name")).collect::<Vec<_>>().join(", ");
    let mut lines = vec![format!("Delete remote {name}. Repository content and versions are not affected.")];
    if kind == RemoteKind::Container {
        let q = [("remote", href.to_string()), ("limit", "100".into())];
        let repos: Page<Value> = c.list(&c.api(RepoKind::Sync.collection()), &q).await?;
        lines.push(format!("{} repository(ies) use it as default remote: {}", repos.count, names(&repos.results)));
    }
    // A pull-through makes a container remote and a container distribution that points at it (`remote` is
    // SET_NULL on delete); neither list has a `remote` filter.
    let mut users: Vec<Value> = vec![];
    for k in [DistKind::Container, DistKind::PullThrough].into_iter().filter(|k| ctx.caps.has_endpoint(k.collection())) {
        let all: Vec<Value> = c.list_all(&c.api(k.collection()), &[("fields", "name,remote".into())], 100_000).await?;
        users.extend(all.into_iter().filter(|d| d["remote"] == href));
    }
    if !users.is_empty() {
        lines.push(format!("{} distribution(s) pull through it and stop pulling new images: {}", users.len(), names(&users)));
    }
    Ok(lines)
}

/// Form fields of a repository; `item` is the repository being edited (none on create). A field stays only when the
/// server's schema has it; `labels` is `pulp_labels`, so it stays. A push repository has no default remote.
fn repo_form(kind: RepoKind, caps: Option<&Capabilities>, item: Option<&Value>) -> Form {
    let v = item.cloned().unwrap_or(Value::Null);
    let mut fields = vec![
        Field::text("name", "Name").required().value(s(&v, "name")),
        Field::text("description", "Description").value(s(&v, "description")),
    ];
    if kind == RepoKind::Sync {
        let remote = Source::Container(ContainerPick::Remotes(RemoteKind::Container));
        fields.push(Field::pick("remote", "Remote", remote).help("default remote for sync; empty = none").value(s(&v, "remote")));
    }
    fields.extend([
        Field::new("retain_repo_versions", "Retain versions", FieldKind::Number)
            .value(s(&v, "retain_repo_versions"))
            .help("empty = keep all versions; a lower number deletes old versions at once (they are named first)"),
        Field::pick("manifest_signing_service", "Manifest signing service", Source::SigningServices)
            .help("signs the manifests that are added; empty = none")
            .value(s(&v, "manifest_signing_service")),
        Field::text("labels", "Labels (k=v,...)").value(format_labels(&v["pulp_labels"])),
    ]);
    fields.retain(|f| f.key == "labels" || caps.is_none_or(|c| c.has_field(kind.schema(), &f.key)));
    let title = if item.is_some() { format!("Edit {} repository", kind.label()) } else { format!("New {} repository", kind.label()) };
    Form::new(title, fields)
}

/// Create (sync repositories only), edit or delete of a container repository. A push repository is made by the first
/// push and removed with its distribution: Pulp has no create or delete for it.
fn repo_action(app: &mut App, kind: RepoKind, act: Act, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    match (kind, act) {
        (_, Act::Edit) | (RepoKind::Sync, Act::Create) => {
            let edit = act == Act::Edit;
            let form = repo_form(kind, caps(app).as_deref(), edit.then_some(&item));
            app.form(form, move |app, f| {
                let body = repo_body(f, edit)?;
                let keep = if edit { retain_keep(&body, "retain_repo_versions") } else { None };
                let (saved, label) = (href.clone(), format!("{} repository {}", if edit { "update" } else { "create" }, f.get("name")));
                let go = move |app: &mut App| {
                    submit(app, label, move |c| async move {
                        Ok(if edit { c.patch(&saved, &body).await? } else { c.post(&c.api(kind.collection()), &body).await? })
                    })
                };
                confirm_retain(app, href.clone(), name.clone(), keep, go);
                Ok(())
            });
        }
        (RepoKind::Sync, Act::Delete) => app.job(format!("impact of deleting {name}"), move |ctx| async move {
            let lines = repo_delete_lines(&ctx, &href, &name).await?;
            ap(move |app| {
                app.confirm_danger(format!("Delete repository {name}"), lines, &name.clone(), move |app| {
                    submit(app, format!("delete repository {name}"), move |c| async move { Ok(c.delete(&href).await?) })
                })
            })
        }),
        _ => {}
    }
}

/// Run `go` at once, or after the typed name when the new retention `keep` of repository `href` makes Pulp delete
/// versions at once.
fn confirm_retain(app: &mut App, href: String, name: String, keep: Option<usize>, go: impl FnOnce(&mut App) + Send + 'static) {
    let Some(k) = keep else { return go(app) };
    app.job(format!("impact of editing {name}"), move |ctx| async move {
        let lines = retain_lines(&ctx, &href, &name, k).await?;
        if lines.is_empty() {
            return ap(go);
        }
        ap(move |app| app.confirm_danger(format!("Edit repository {name}"), lines, &name.clone(), go))
    });
}

/// The confirm lines of a retention `k` of repository `href`; empty when Pulp deletes no version.
async fn retain_lines(ctx: &Ctx, href: &str, name: &str, k: usize) -> anyhow::Result<Vec<String>> {
    let c = &ctx.client;
    let rows: Vec<Value> = c.list_all(&format!("{href}versions/"), &[("fields", "pulp_href".into())], 100_000).await?;
    let versions: Vec<String> = rows.iter().map(|v| s(v, "pulp_href")).collect();
    let latest = versions.iter().max_by_key(|v| version_number(v)).cloned().unwrap_or_default();
    let ds = container::distributions(c).await?;
    let gone = retained_away(&versions, |v| !container::protecting(v, &latest, &ds).is_empty(), k);
    if gone.is_empty() {
        return Ok(vec![]);
    }
    let numbers: Vec<String> = gone.iter().map(|v| version_number(v).to_string()).collect();
    Ok(vec![
        format!("Retain versions {k}: Pulp deletes these versions of {name} at once:"),
        format!("  {}", numbers.join(", ")),
        "Pulp keeps the versions that a distribution serves and the newest others.".into(),
    ])
}

/// The confirm lines of a repository delete: its versions and the distributions that serve it.
async fn repo_delete_lines(ctx: &Ctx, href: &str, name: &str) -> anyhow::Result<Vec<String>> {
    let c = &ctx.client;
    let versions: Page<Value> = c.list(&format!("{href}versions/"), &[("limit", "1".into())]).await?;
    let ds = container::distributions(c).await?;
    let users =
        served_by(&ds, |d| d.repository.as_deref() == Some(href) || d.repository_version.as_ref().is_some_and(|v| v.starts_with(href)));
    let mut lines = vec![format!("Deletes repository {name} with all {} versions.", versions.count)];
    if users.is_empty() {
        lines.push("No distribution serves it.".into());
    } else {
        lines.push(format!("WARNING: {} distribution(s) serve it and stop serving:", users.len()));
        lines.extend(users);
    }
    Ok(lines)
}

/// An action on a container row of `Kind::Versions`.
pub fn version_action(app: &mut App, act: Act, item: Value) {
    if act == Act::Content {
        open_tags(app, s(&item, "pulp_href"));
    }
}

fn open_tags(app: &mut App, version: String) {
    app.push(Kind::Container(ContainerScreen::Content { version, kind: ContentKind::Tag }));
}

#[cfg(test)]
mod tests {
    use crate::pulp::container::ContentKind;
    use crate::tui::actions;
    use crate::tui::actions::tests::{API, connected};
    use crate::tui::app::Screen;
    use crate::tui::kinds::{Act, Kind};
    use crate::tui::kinds_container::ContainerScreen;
    use serde_json::json;

    #[tokio::test]
    async fn a_container_version_opens_its_tags() {
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        let v = format!("{API}repositories/container/container/1/versions/3/");
        app.list.kind = Kind::Versions(None);
        actions::run(&mut app, Act::Content, json!({ "pulp_href": v, "number": 3 }));
        assert_eq!(app.screen, Screen::List(Kind::Container(ContainerScreen::Content { version: v, kind: ContentKind::Tag })));
    }

    #[tokio::test]
    async fn a_container_repository_opens_its_versions_and_the_tags_of_its_latest_version() {
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        let repo = format!("{API}repositories/container/container-push/1/");
        let latest = format!("{repo}versions/2/");
        let row = json!({ "pulp_href": repo, "name": "ns/web", "latest_version_href": latest });
        app.list.kind = Kind::Container(ContainerScreen::Repos(RepoKind::Push));
        actions::run(&mut app, Act::Versions, row.clone());
        assert_eq!(app.screen, Screen::List(Kind::Versions(Some((repo, "ns/web".into())))));
        assert_eq!(app.last_repo, None, "last_repo holds RPM, File and Deb repositories only");
        app.list.kind = Kind::Container(ContainerScreen::Repos(RepoKind::Push));
        actions::run(&mut app, Act::Content, row);
        assert_eq!(app.screen, Screen::List(Kind::Container(ContainerScreen::Content { version: latest, kind: ContentKind::Tag })));
    }

    use crate::pulp::Capabilities;
    use crate::pulp::container::{RemoteKind, RepoKind};
    use crate::tui::actions::tests::{answer, bodies, fill_and_submit, get, page, settle};
    use crate::tui::app::Modal;

    fn remotes(k: RemoteKind) -> Kind {
        Kind::Container(ContainerScreen::Remotes(k))
    }

    #[tokio::test]
    async fn container_remote_create_sends_the_registry_fields() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}remotes/container/container/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = remotes(RemoteKind::Container);
        actions::run(&mut app, Act::Create, json!(null));
        let values = [("name", "hello"), ("url", "https://quay.io"), ("upstream_name", "podman/hello"), ("includes", "latest, v1.*")];
        fill_and_submit(&mut app, &values);
        settle(&mut app, &mut rx).await;
        let b = bodies(&server, "POST", &c).await.remove(0);
        assert_eq!((b["upstream_name"].clone(), b["includes"].clone()), (json!("podman/hello"), json!(["latest", "v1.*"])));
        assert!(b.get("sigstore").is_none() && b.get("excludes").is_none(), "empty fields are not sent: {b}");
    }

    #[tokio::test]
    async fn container_remote_edit_clears_a_list_with_an_empty_field() {
        let server = wiremock::MockServer::start().await;
        let href = format!("{API}remotes/container/container/1/");
        answer(&server, "PATCH", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = remotes(RemoteKind::Container);
        let item = json!({ "pulp_href": href, "name": "hello", "url": "https://quay.io", "upstream_name": "podman/hello",
            "includes": ["latest", "v1.*"], "excludes": ["v2.*"], "sigstore": null });
        actions::run(&mut app, Act::Edit, item);
        fill_and_submit(&mut app, &[("excludes", "")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "PATCH", &href).await, [json!({ "excludes": [] })], "only the changed list, as []");
    }

    #[test]
    fn pull_through_remote_fields_follow_the_schema() {
        use super::remote_form_fields;
        let keys =
            |k, caps: Option<&Capabilities>| remote_form_fields(k, caps, &json!(null)).into_iter().map(|f| f.key).collect::<Vec<_>>();
        let all = keys(RemoteKind::PullThrough, None);
        assert!(all.contains(&"includes".into()) && all.contains(&"excludes".into()), "{all:?}");
        assert!(!all.contains(&"upstream_name".into()) && !all.contains(&"sigstore".into()), "{all:?}");
        let mut caps = Capabilities::default();
        caps.schemas.insert("container.ContainerPullThroughRemote".into(), ["name", "url"].map(String::from).into());
        assert_eq!(keys(RemoteKind::PullThrough, Some(&caps)), ["name", "url", "labels"]);
        let container = keys(RemoteKind::Container, None);
        assert_eq!(container[..2], ["name", "url"]);
        assert!(["upstream_name", "includes", "excludes", "sigstore", "total_timeout"].iter().all(|k| container.contains(&k.to_string())));
    }

    #[test]
    fn a_new_pull_through_remote_starts_with_a_policy_that_the_server_takes() {
        use super::remote_form_fields;
        // Pulp takes only `on_demand` for a pull-through remote (its own policy enum).
        let mut caps = Capabilities::default();
        caps.refs.insert(("container.ContainerPullThroughRemote".into(), "policy".into()), "Policy7e0Enum".into());
        caps.enums.insert("Policy7e0Enum".into(), vec!["on_demand".into()]);
        let policy = |k, caps| remote_form_fields(k, caps, &json!(null)).into_iter().find(|f| f.key == "policy").unwrap().value;
        assert_eq!(policy(RemoteKind::PullThrough, Some(&caps)), "on_demand");
        assert_eq!(policy(RemoteKind::Container, None), "immediate", "the default of a remote that takes all three");
    }

    #[tokio::test]
    async fn old_servers_filter_tags_with_include_tags() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}remotes/container/container/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        let mut caps = Capabilities::default();
        let old = ["name", "url", "upstream_name", "include_tags", "exclude_tags", "sigstore"];
        caps.schemas.insert("container.ContainerRemote".into(), old.map(String::from).into());
        app.conn.as_mut().unwrap().caps = caps.into();
        app.list.kind = remotes(RemoteKind::Container);
        actions::run(&mut app, Act::Create, json!(null));
        let Some(Modal::Form { form, .. }) = &app.modal else { panic!("no form") };
        let keys: Vec<&str> = form.fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["name", "url", "labels", "upstream_name", "include_tags", "exclude_tags", "sigstore"]);
        fill_and_submit(&mut app, &[("name", "h"), ("url", "https://quay.io"), ("upstream_name", "a/b"), ("include_tags", "x, y")]);
        settle(&mut app, &mut rx).await;
        let b = bodies(&server, "POST", &c).await.remove(0);
        assert_eq!(b["include_tags"], json!(["x", "y"]), "{b}");
        assert!(b.get("includes").is_none(), "{b}");
    }

    #[tokio::test]
    async fn container_remote_delete_names_its_repositories_and_pull_through_users() {
        let server = wiremock::MockServer::start().await;
        let href = format!("{API}remotes/container/container/1/");
        let repos = page(json!([{ "pulp_href": format!("{API}repositories/container/container/1/"), "name": "web" }]));
        get(&server, &format!("{API}repositories/container/container/"), repos).await;
        let dists = page(json!([
            { "pulp_href": format!("{API}distributions/container/pull-through/1/"), "name": "mirror", "remote": href },
            { "pulp_href": format!("{API}distributions/container/pull-through/2/"), "name": "other", "remote": format!("{API}remotes/container/pull-through/9/") },
        ]));
        get(&server, &format!("{API}distributions/container/pull-through/"), dists).await;
        // A pull-through makes a container remote and a container distribution that points at it.
        let cached = page(json!([
            { "pulp_href": format!("{API}distributions/container/container/1/"), "name": "cached", "remote": href },
            { "pulp_href": format!("{API}distributions/container/container/2/"), "name": "plain", "remote": format!("{API}remotes/container/container/9/") },
            { "pulp_href": format!("{API}distributions/container/container/3/"), "name": "pushed", "remote": null },
        ]));
        get(&server, &format!("{API}distributions/container/container/"), cached).await;
        answer(&server, "DELETE", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = remotes(RemoteKind::Container);
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": href, "name": "hello" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Delete remote hello. Repository content and versions are not affected.",
                "1 repository(ies) use it as default remote: web",
                "2 distribution(s) pull through it and stop pulling new images: cached, mirror",
            ]
        );
        assert_eq!(typed.as_deref(), Some("hello"));
        on_yes.unwrap()(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(server.received_requests().await.unwrap().iter().filter(|r| r.method.as_str() == "DELETE").count(), 1);
    }

    fn repos(k: RepoKind) -> Kind {
        Kind::Container(ContainerScreen::Repos(k))
    }

    #[tokio::test]
    async fn container_repository_create_sends_the_schema_fields() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}repositories/container/container/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = repos(RepoKind::Sync);
        actions::run(&mut app, Act::Create, json!(null));
        fill_and_submit(&mut app, &[("name", "web"), ("remote", "/r/1/"), ("retain_repo_versions", "2")]);
        settle(&mut app, &mut rx).await;
        // The form always sends the labels (an empty object); the other fields are the ones that were filled.
        let b = bodies(&server, "POST", &c).await.remove(0);
        assert_eq!(b, json!({ "name": "web", "remote": "/r/1/", "retain_repo_versions": 2, "pulp_labels": {} }));
    }

    #[test]
    fn container_repository_fields_follow_the_schema_and_the_kind() {
        use super::repo_form;
        let keys = |k, caps: Option<&Capabilities>| repo_form(k, caps, None).fields.into_iter().map(|f| f.key).collect::<Vec<_>>();
        let all = ["name", "description", "remote", "retain_repo_versions", "manifest_signing_service", "labels"];
        assert_eq!(keys(RepoKind::Sync, None), all);
        assert_eq!(keys(RepoKind::Push, None), all.iter().filter(|k| **k != "remote").copied().collect::<Vec<_>>());
        let mut caps = Capabilities::default();
        caps.schemas.insert("container.ContainerRepository".into(), ["name", "remote"].map(String::from).into());
        assert_eq!(keys(RepoKind::Sync, Some(&caps)), ["name", "remote", "labels"]);
    }

    #[test]
    fn push_repositories_are_edited_never_created_or_deleted() {
        let acts = |k| ContainerScreen::Repos(k).actions();
        assert_eq!(acts(RepoKind::Push), [Act::Versions, Act::Content, Act::Edit, Act::ObjectRoles, Act::Inspect]);
        assert_eq!(
            acts(RepoKind::Sync),
            [Act::Versions, Act::Content, Act::Create, Act::Edit, Act::Delete, Act::ObjectRoles, Act::Inspect]
        );
    }

    fn dist(name: &str, k: &str, href: &str) -> serde_json::Value {
        json!({ "pulp_href": format!("{API}distributions/container/container/{name}/"), "name": name, "base_path": name.to_lowercase(), k: href })
    }

    #[tokio::test]
    async fn a_lower_retention_names_the_container_versions_pulp_deletes() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        let v = |n: u32| json!({ "pulp_href": format!("{r}versions/{n}/") });
        get(&server, &format!("{r}versions/"), page(json!([v(1), v(2), v(3), v(4)]))).await;
        let ds = json!([dist("A", "repository_version", &format!("{r}versions/1/")), dist("B", "repository", &r)]);
        get(&server, &format!("{API}distributions/container/container/"), page(ds)).await;
        answer(&server, "PATCH", &r, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = repos(RepoKind::Sync);
        let item = json!({ "pulp_href": r, "name": "web", "retain_repo_versions": 5, "pulp_labels": {} });
        actions::run(&mut app, Act::Edit, item);
        fill_and_submit(&mut app, &[("retain_repo_versions", "1")]);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm") };
        // Free: v3, v2 (v1 is pinned, v4 is the latest that B follows). The newest free one stays; v2 goes.
        assert_eq!(
            lines,
            [
                "Retain versions 1: Pulp deletes these versions of web at once:",
                "  2",
                "Pulp keeps the versions that a distribution serves and the newest others."
            ]
        );
        assert_eq!(typed.as_deref(), Some("web"));
        assert!(bodies(&server, "PATCH", &r).await.is_empty(), "nothing is sent before the typed name");
        on_yes.unwrap()(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "PATCH", &r).await, [json!({ "retain_repo_versions": 1 })]);
    }

    #[tokio::test]
    async fn container_repository_delete_names_the_distributions_that_serve_it() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        get(&server, &format!("{r}versions/"), page(json!([{}, {}, {}]))).await;
        let ds = json!([
            dist("A", "repository", &r),
            dist("B", "repository_version", &format!("{r}versions/2/")),
            dist("C", "repository", &format!("{API}repositories/container/container/2/")),
        ]);
        get(&server, &format!("{API}distributions/container/container/"), page(ds)).await;
        answer(&server, "DELETE", &r, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = repos(RepoKind::Sync);
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": r, "name": "web" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            ["Deletes repository web with all 3 versions.", "WARNING: 2 distribution(s) serve it and stop serving:", "  A (a)", "  B (b)"]
        );
        assert_eq!(typed.as_deref(), Some("web"));
        on_yes.unwrap()(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "DELETE", &r).await.len(), 1);
    }

    #[tokio::test]
    async fn a_container_repository_that_no_distribution_serves_says_so() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        get(&server, &format!("{r}versions/"), page(json!([{}]))).await;
        get(&server, &format!("{API}distributions/container/container/"), page(json!([]))).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = repos(RepoKind::Sync);
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": r, "name": "web" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines, ["Deletes repository web with all 1 versions.", "No distribution serves it."]);
    }

    #[tokio::test]
    async fn pull_through_remote_delete_leaves_out_the_repository_line_and_an_empty_distribution_line() {
        let server = wiremock::MockServer::start().await;
        let href = format!("{API}remotes/container/pull-through/1/");
        get(&server, &format!("{API}distributions/container/pull-through/"), page(json!([]))).await;
        get(&server, &format!("{API}distributions/container/container/"), page(json!([]))).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = remotes(RemoteKind::PullThrough);
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": href, "name": "mirror" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines, ["Delete remote mirror. Repository content and versions are not affected."]);
    }
}
