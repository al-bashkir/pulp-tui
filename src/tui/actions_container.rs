//! pulp_container actions: the container screens and the container rows of the Versions screen.

use super::actions::{ap, caps, remote_fields, remote_policies, save_remote, submit, tuning_fields};
use super::app::{App, Ctx};
use super::form::{Field, Form};
use super::kinds::{Act, Kind, s};
use super::kinds_container::ContainerScreen;
use crate::pulp::Capabilities;
use crate::pulp::client::Page;
use crate::pulp::container::{ContentKind, DistKind, RemoteKind, RepoKind};
use serde_json::Value;

pub fn run(app: &mut App, screen: ContainerScreen, act: Act, item: Value) {
    match (screen, act) {
        // `app.last_repo` stays: it names RPM, File and Deb repositories only.
        (ContainerScreen::Repos(_), Act::Versions) => app.push(Kind::Versions(Some((s(&item, "pulp_href"), s(&item, "name"))))),
        (ContainerScreen::Repos(_), Act::Content) => match item["latest_version_href"].as_str() {
            Some(v) => open_tags(app, v.into()),
            None => app.error("repository has no versions"),
        },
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
        use crate::pulp::container::RepoKind;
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
    use crate::pulp::container::RemoteKind;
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
