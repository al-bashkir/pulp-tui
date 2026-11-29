//! pulp_container against a live Pulp: a `podman push` of the fixture image, then the read-only container screens
//! (repositories, versions, tags and manifests, distributions with the registry path, namespaces, Inspect).

mod common;

use common::*;
use pulp_tui::pulp::client::Page;
use pulp_tui::pulp::container::{self, ContentKind, DistKind, RemoteKind, RepoKind};
use pulp_tui::pulp::{Feature, PulpClient};
use pulp_tui::tui::actions::run;
use pulp_tui::tui::app::{App, Modal, Msg, Screen};
use pulp_tui::tui::kinds::{Act, Kind};
use pulp_tui::tui::kinds_container::ContainerScreen;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

/// The registry port of pulp1 (`pulp-env.sh`).
const PULP1: u16 = 8080;

/// podman push of `localhost/pulp-tui-fixture:<n>` (`pulp-env.sh container-image`) to `127.0.0.1:<port>/<path>:<tag>`.
fn push(port: u16, n: u8, path: &str, tag: &str) {
    let password = std::env::var("PULP_TUI_TEST_PASSWORD").unwrap_or_else(|_| "password".into());
    let out = std::process::Command::new("podman")
        .args(["push", "--tls-verify=false", "--creds", &format!("admin:{password}")])
        .arg(format!("localhost/pulp-tui-fixture:{n}"))
        .arg(format!("docker://127.0.0.1:{port}/{path}:{tag}"))
        .output()
        .expect("podman runs");
    assert!(out.status.success(), "podman push to {path}:{tag} failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr));
}

/// The distribution that a push to `path` made (Pulp names it `path`).
async fn pushed(c: &PulpClient, path: &str) -> Value {
    let page: Page<Value> = c.list(&c.api(DistKind::Container.collection()), &[("name", path.to_string())]).await.unwrap();
    page.results.into_iter().next().unwrap_or_else(|| panic!("no distribution {path}"))
}

#[tokio::test]
async fn a_pushed_image_shows_on_the_container_screens() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr");
    let path = format!("{prefix}/web");
    push(PULP1, 1, &path, "1");
    // A push makes a push repository on older servers and a container repository on newer ones.
    let d = pushed(&c, &path).await;
    let repo = d["repository"].as_str().unwrap().to_string();
    let kind = RepoKind::from_href(&repo).unwrap_or_else(|| panic!("not a container repository: {repo}"));

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Repos(kind)), &path).await;
    let r = row(&app, "name", &path).unwrap_or_else(|| panic!("no repository {path}: {:?}", app.list.items));
    run(&mut app, Act::Inspect, r.clone());
    settle(&mut app, &mut rx).await;
    let Some(Modal::Text { title, .. }) = app.modal.take() else { panic!("no inspect: {:?}", texts(&app)) };
    assert_eq!(title, format!("Inspect {path}"));

    run(&mut app, Act::Versions, r);
    settle(&mut app, &mut rx).await;
    assert_eq!(app.screen, Screen::List(Kind::Versions(Some((repo.clone(), path.clone())))));
    assert_eq!(app.list.error, None);
    let newest = app.list.items.first().cloned().unwrap_or_else(|| panic!("no versions: {:?}", texts(&app)));
    let version = latest(&c, &repo).await;
    assert_eq!(newest["pulp_href"], version, "newest first");

    run(&mut app, Act::Content, newest);
    settle(&mut app, &mut rx).await;
    assert_eq!(app.list.kind, Kind::Container(ContainerScreen::Content { version, kind: ContentKind::Tag }));
    assert_eq!(app.list.error, None);
    let tags: Vec<&str> = app.list.items.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(tags, ["1"]);
    let manifests = app.list.kind.toggle().unwrap();
    open_list(&mut app, &mut rx, manifests, "").await;
    let digests: Vec<&str> = app.list.items.iter().filter_map(|m| m["digest"].as_str()).collect();
    assert!(matches!(digests[..], [d] if d.starts_with("sha256:")), "{digests:?}");

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Distributions(DistKind::Container)), &path).await;
    let dist = row(&app, "name", &path).unwrap_or_else(|| panic!("no distribution {path}: {:?}", app.list.items));
    assert!(dist["registry_path"].as_str().unwrap().ends_with(&format!("/{path}")), "{dist}");

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));

    // The namespace goes with its distributions and the repository of the push.
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// Create, edit and delete the remote `name` of `kind` through the TUI. `extra` fills the fields of the create form.
async fn remote_round_trip(
    app: &mut App,
    rx: &mut UnboundedReceiver<Msg>,
    c: &PulpClient,
    kind: RemoteKind,
    name: &str,
    extra: &[(&str, &str)],
) {
    let screen = Kind::Container(ContainerScreen::Remotes(kind));
    open_list(app, rx, screen, name).await;
    run(app, Act::Create, Value::Null);
    // Servers before pulp_container 2.28 have `include_tags` where newer ones have `includes`.
    let includes = if form_has(app, "includes") { "includes" } else { "include_tags" };
    fill(app, &[&[("name", name), ("url", &upstream_from_downstream()), (includes, "1")], extra].concat());
    settle_tasks(app, rx).await;
    open_list(app, rx, app.list.kind.clone(), name).await;
    let r = row(app, "name", name).unwrap_or_else(|| panic!("no remote {name}: {:?} {:?}", app.list.items, texts(app)));
    let href = r["pulp_href"].as_str().unwrap().to_string();
    let read = async || c.get::<Value>(&href, &[]).await.unwrap()[includes].clone();
    assert_eq!(read().await, serde_json::json!(["1"]));

    run(app, Act::Edit, r.clone());
    fill(app, &[(includes, "1, 2")]);
    settle_tasks(app, rx).await;
    assert_eq!(read().await, serde_json::json!(["1", "2"]));

    run(app, Act::Delete, r);
    settle(app, rx).await;
    let (lines, typed) = yes(app);
    assert_eq!(typed.as_deref(), Some(name), "{lines:?}");
    assert!(lines[0].starts_with(&format!("Delete remote {name}.")), "{lines:?}");
    settle_tasks(app, rx).await;
    open_list(app, rx, app.list.kind.clone(), name).await;
    assert_eq!(row(app, "name", name), None, "the remote is gone");
}

#[tokio::test]
async fn container_remotes_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-remote");
    remote_round_trip(&mut app, &mut rx, &c, RemoteKind::Container, &format!("{prefix}-c"), &[("upstream_name", &format!("{prefix}/up"))])
        .await;
    if app.conn.as_ref().unwrap().caps.has_endpoint(RemoteKind::PullThrough.collection()) {
        remote_round_trip(&mut app, &mut rx, &c, RemoteKind::PullThrough, &format!("{prefix}-p"), &[]).await;
    } else {
        eprintln!("skipping the pull-through remote: the server has no {}", RemoteKind::PullThrough.collection());
    }
}

#[tokio::test]
async fn container_repositories_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-repo");
    let (name, sync) = (format!("{prefix}-s"), Kind::Container(ContainerScreen::Repos(RepoKind::Sync)));
    let body = serde_json::json!({ "name": name, "url": upstream_from_downstream(), "upstream_name": format!("{prefix}/up") });
    let remote = create(&c, RemoteKind::Container.collection(), body, "/remotes/").await;

    open_list(&mut app, &mut rx, sync.clone(), &name).await;
    run(&mut app, Act::Create, Value::Null);
    fill(&mut app, &[("name", &name), ("remote", &remote), ("retain_repo_versions", "2")]);
    settle_tasks(&mut app, &mut rx).await;
    open_list(&mut app, &mut rx, sync.clone(), &name).await;
    let r = row(&app, "name", &name).unwrap_or_else(|| panic!("no repository {name}: {:?} {:?}", app.list.items, texts(&app)));
    let href = r["pulp_href"].as_str().unwrap().to_string();
    let read = async |key: &str| c.get::<Value>(&href, &[]).await.unwrap()[key].clone();
    assert_eq!((read("remote").await, read("retain_repo_versions").await), (remote.clone().into(), 2.into()));

    run(&mut app, Act::Edit, r.clone());
    fill(&mut app, &[("description", "edited")]);
    settle_tasks(&mut app, &mut rx).await;
    assert_eq!(read("description").await, "edited");

    run(&mut app, Act::Delete, r);
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!(typed.as_deref(), Some(name.as_str()), "{lines:?}");
    assert!(lines[0].starts_with(&format!("Deletes repository {name} with all ")), "{lines:?}");
    assert_eq!(lines[1], "No distribution serves it.");
    settle_tasks(&mut app, &mut rx).await;
    open_list(&mut app, &mut rx, sync, &name).await;
    assert_eq!(row(&app, "name", &name), None, "the repository is gone");
    cleanup(&c, &[&remote]).await;

    // Pulp has no create or delete for a push repository, only the edit. Newer servers make a container repository
    // on push, which the sync screen above handles.
    let path = format!("{prefix}/p");
    push(PULP1, 1, &path, "1");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    if RepoKind::from_href(&repo) == Some(RepoKind::Push) {
        open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Repos(RepoKind::Push)), &path).await;
        let r = row(&app, "name", &path).unwrap_or_else(|| panic!("no push repository {path}: {:?}", app.list.items));
        run(&mut app, Act::Edit, r);
        fill(&mut app, &[("description", "pushed")]);
        settle_tasks(&mut app, &mut rx).await;
        assert_eq!(c.get::<Value>(&repo, &[]).await.unwrap()["description"], "pushed");
    } else {
        eprintln!("no push repository: this server makes container repositories on push");
    }
    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// Whether repository `href` is gone (HTTP 404); any other error fails the test.
async fn gone(c: &PulpClient, href: &str) -> bool {
    match c.get::<Value>(href, &[]).await {
        Ok(_) => false,
        Err(e) if e.is_not_found() => true,
        Err(e) => panic!("read {href}: {e}"),
    }
}

/// Delete distribution row `d` of the open list through the TUI; returns the confirm lines.
async fn delete_row(app: &mut App, rx: &mut UnboundedReceiver<Msg>, d: Value) -> Vec<String> {
    let name = d["name"].as_str().unwrap().to_string();
    run(app, Act::Delete, d);
    settle(app, rx).await;
    let (lines, typed) = yes(app);
    assert_eq!(typed.as_deref(), Some(name.as_str()), "{lines:?}");
    settle_tasks(app, rx).await;
    lines
}

/// The delete confirm names a repository exactly when Pulp deletes it with the distribution: the repository of a push
/// (a push repository on older servers, a container repository with one distribution on newer ones), and a container
/// repository made by the API with a distribution made through the form (deleted only by newer servers).
#[tokio::test]
async fn distribution_delete_names_exactly_what_pulp_deletes() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if !caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-dist");
    let screen = Kind::Container(ContainerScreen::Distributions(DistKind::Container));
    let named = |lines: &[String]| lines.iter().any(|l| l.contains("Pulp also deletes"));

    let path = format!("{prefix}/web");
    push(PULP1, 1, &path, "1");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    open_list(&mut app, &mut rx, screen.clone(), &path).await;
    let d = row(&app, "name", &path).unwrap_or_else(|| panic!("no distribution {path}: {:?}", app.list.items));
    if RepoKind::from_href(&repo) == Some(RepoKind::Push) {
        run(&mut app, Act::Create, Value::Null);
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form: {:?}", texts(&app)) };
        for (k, v) in [
            ("name", format!("{prefix}-v")),
            ("base_path", format!("{prefix}/v")),
            ("mode", "one version".into()),
            ("repository", repo.clone()),
        ] {
            form.fields.iter_mut().find(|f| f.key == k).unwrap_or_else(|| panic!("no field {k}")).value = v;
        }
        let refused = submit(&mut app, &form).unwrap_err();
        assert_eq!(refused, "Pulp does not serve one version of a push repository: choose Serve = repository (latest)");
        assert!(app.jobs.is_empty(), "refused before any request");
    } else {
        eprintln!("skipping the one-version refusal: this server makes container repositories on push");
    }
    let lines = delete_row(&mut app, &mut rx, d).await;
    assert_eq!(named(&lines), gone(&c, &repo).await, "{lines:?}");

    let name = format!("{prefix}-s");
    let sync = create(&c, RepoKind::Sync.collection(), serde_json::json!({ "name": name }), "/repositories/").await;
    open_list(&mut app, &mut rx, screen.clone(), &name).await;
    run(&mut app, Act::Create, Value::Null);
    let base = format!("{prefix}/s");
    fill(&mut app, &[("name", &name), ("base_path", &base), ("repository", &sync)]);
    settle_tasks(&mut app, &mut rx).await;
    open_list(&mut app, &mut rx, screen, &name).await;
    let d = row(&app, "name", &name).unwrap_or_else(|| panic!("no distribution {name}: {:?} {:?}", app.list.items, texts(&app)));
    assert!(d["registry_path"].as_str().unwrap().ends_with(&format!("/{base}")), "{d}");
    assert_eq!(d["repository"], sync.as_str());
    let lines = delete_row(&mut app, &mut rx, d).await;
    assert_eq!(named(&lines), gone(&c, &sync).await, "{lines:?}");
    assert_eq!(named(&lines), container::deletes_sole_repository(&caps), "{lines:?}");
    cleanup(&c, &[&sync]).await;

    if caps.has_endpoint(DistKind::PullThrough.collection()) && caps.has_endpoint(RemoteKind::PullThrough.collection()) {
        let name = format!("{prefix}-pt");
        let body = serde_json::json!({ "name": name, "url": upstream_from_downstream(), "policy": "on_demand" });
        let remote = create(&c, RemoteKind::PullThrough.collection(), body, "/remotes/").await;
        let screen = Kind::Container(ContainerScreen::Distributions(DistKind::PullThrough));
        open_list(&mut app, &mut rx, screen.clone(), &name).await;
        run(&mut app, Act::Create, Value::Null);
        fill(&mut app, &[("name", &name), ("base_path", &format!("{prefix}/pt")), ("remote", &remote)]);
        settle_tasks(&mut app, &mut rx).await;
        open_list(&mut app, &mut rx, screen.clone(), &name).await;
        let d = row(&app, "name", &name).unwrap_or_else(|| panic!("no distribution {name}: {:?} {:?}", app.list.items, texts(&app)));
        assert_eq!(d["remote"], remote.as_str());
        // pulp_container 2.30 keeps the base path in a marker label (`base_path` is then a UUID), 2.27 and older in
        // `base_path`. The edit form leaves out a marked base path (Pulp refuses to change it) and refuses to drop the label.
        let marked = DistKind::PullThrough.marked_path(&d).map(String::from);
        assert_eq!(marked.as_deref().or(d["base_path"].as_str()), Some(format!("{prefix}/pt").as_str()), "{d}");
        run(&mut app, Act::Edit, d.clone());
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form: {:?}", texts(&app)) };
        assert_eq!(form.fields.iter().any(|f| f.key == "base_path"), marked.is_none(), "{d}");
        if marked.is_some() {
            form.fields.iter_mut().find(|f| f.key == "labels").unwrap().value = String::new();
            assert!(submit(&mut app, &form).unwrap_err().starts_with("keep the label pulp_container.pull_through="));
        } else {
            eprintln!("no pull-through marker label on this server (pulp_container 2.27 and older): the base path is editable");
        }
        let lines = delete_row(&mut app, &mut rx, d).await;
        assert_eq!(lines, [format!("Delete pull-through distribution {name}.")], "no pull yet: nothing else goes");
        open_list(&mut app, &mut rx, screen, &name).await;
        assert_eq!(row(&app, "name", &name), None, "the pull-through distribution is gone");
        cleanup(&c, &[&remote]).await;
    } else {
        eprintln!("skipping the pull-through distribution: the server has no {}", DistKind::PullThrough.collection());
    }
    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// The namespace delete confirm names the distributions that Pulp deletes with the namespace and the repositories that
/// go with them; after the delete they are gone. A namespace made through the form is not touched.
#[tokio::test]
async fn namespace_delete_names_everything_it_deletes() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if !caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-ns");
    let screen = Kind::Container(ContainerScreen::Namespaces);
    let paths = [format!("{prefix}/a"), format!("{prefix}/b")];
    let mut repos = vec![];
    for path in &paths {
        push(PULP1, 1, path, "1");
        repos.push(pushed(&c, path).await["repository"].as_str().unwrap().to_string());
    }

    let other = format!("{prefix}x");
    open_list(&mut app, &mut rx, screen.clone(), &other).await;
    run(&mut app, Act::Create, Value::Null);
    fill(&mut app, &[("name", &other)]);
    settle_tasks(&mut app, &mut rx).await;
    open_list(&mut app, &mut rx, screen.clone(), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    let other_ns = row(&app, "name", &other).unwrap_or_else(|| panic!("no namespace {other}: {:?} {:?}", app.list.items, texts(&app)));

    run(&mut app, Act::Delete, ns);
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!(typed.as_deref(), Some(prefix.as_str()), "{lines:?}");
    assert_eq!(lines[0], format!("Delete namespace {prefix} and everything in it:"), "{lines:?}");
    assert!(lines[1].starts_with("  2 distribution(s): ") && paths.iter().all(|p| lines[1].contains(p)), "{lines:?}");
    // A push repository always goes; a container repository that one distribution serves, only on newer servers.
    let goes = |repo: &String| RepoKind::from_href(repo) == Some(RepoKind::Push) || container::deletes_sole_repository(&caps);
    let named = lines.iter().find(|l| l.contains("repository(ies)")).cloned().unwrap_or_default();
    assert_eq!(lines.last().map(String::as_str), Some("Pulp cannot undo this."), "{lines:?}");
    settle_tasks(&mut app, &mut rx).await;
    for (repo, path) in repos.iter().zip(&paths) {
        assert_eq!(gone(&c, repo).await, goes(repo), "{repo}: {lines:?}");
        assert_eq!(named.contains(path.as_str()), goes(repo), "{path}: {lines:?}");
    }
    let q = [("base_path__contains", format!("{prefix}/"))];
    let near: Page<Value> = c.list(&c.api(DistKind::Container.collection()), &q).await.unwrap();
    let left: Vec<&Value> =
        near.results.iter().filter(|d| d["base_path"].as_str().is_some_and(|p| p.starts_with(&format!("{prefix}/")))).collect();
    assert!(left.is_empty(), "no distribution of the namespace is left: {left:?}");
    open_list(&mut app, &mut rx, screen, &prefix).await;
    assert_eq!(row(&app, "name", &prefix), None, "the namespace is gone");
    assert!(row(&app, "name", &other).is_some(), "the namespace {other} stays");
    cleanup(&c, &[other_ns["pulp_href"].as_str().unwrap()]).await;
}

/// Compare, Repair and Delete of container versions through the TUI. The pushed distribution follows its repository,
/// so Pulp refuses the delete of the latest version and the TUI says why; an older version goes after the typed confirm.
/// Where a push makes a push repository (older servers), its versions are read-only: no Repair, no Delete.
#[tokio::test]
async fn container_versions_compare_repair_and_delete_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-ver");
    let path = format!("{prefix}/v");
    push(PULP1, 1, &path, "1");
    push(PULP1, 2, &path, "2");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    open_list(&mut app, &mut rx, Kind::Versions(Some((repo.clone(), path.clone()))), "").await;
    let numbered: Vec<Value> = app.list.items.iter().filter(|v| v["number"].as_u64().is_some_and(|n| n > 0)).cloned().collect();
    assert!(numbered.len() >= 2, "a push makes a version per image: {numbered:?}");
    let (newest, oldest) = (numbered[0].clone(), numbered[numbered.len() - 1].clone());
    assert_eq!(newest["pulp_href"], latest(&c, &repo).await.as_str(), "newest first");
    let oldest_href = oldest["pulp_href"].as_str().unwrap().to_string();

    app.list.marked = [oldest_href.clone()].into();
    run(&mut app, Act::Compare, newest.clone());
    settle(&mut app, &mut rx).await;
    let Some(Modal::Text { lines, .. }) = app.modal.take() else { panic!("no comparison: {:?}", texts(&app)) };
    assert!(lines.contains(&"+ tag 2".to_string()), "{lines:?}");

    if RepoKind::from_href(&repo) == Some(RepoKind::Push) {
        for v in [&newest, &oldest] {
            let acts = app.available_actions(v);
            assert!(!acts.contains(&Act::Repair) && !acts.contains(&Act::Delete), "a push version is read-only: {acts:?}");
        }
        drop_namespace(&c, &prefix).await;
        return;
    }
    run(&mut app, Act::Repair, newest.clone());
    fill(&mut app, &[]);
    settle(&mut app, &mut rx).await;
    yes(&mut app);
    settle_tasks(&mut app, &mut rx).await;
    assert!(texts(&app).iter().any(|t| t.ends_with("0 missing, 0 corrupt, 0 repaired")), "{:?}", texts(&app));

    run(&mut app, Act::Delete, newest.clone());
    settle(&mut app, &mut rx).await;
    let Some(Modal::Text { title, lines, .. }) = app.modal.take() else { panic!("no refusal: {:?}", texts(&app)) };
    assert_eq!(title, format!("Cannot delete version {}", newest["number"]), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("follows the repository; this is its latest version")), "{lines:?}");

    run(&mut app, Act::Delete, oldest.clone());
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!(typed.as_deref(), Some(pulp_tui::tui::kinds::short(&oldest_href).as_str()), "{lines:?}");
    settle_tasks(&mut app, &mut rx).await;
    assert!(gone(&c, &oldest_href).await, "the version is deleted");
    assert!(app.list.marked.is_empty(), "its mark goes with it");

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// The registry port of pulp2 (`pulp-env.sh`).
const PULP2: u16 = 8081;

/// The namespace of `prefix` on `c`, removed with its distributions (best effort).
async fn drop_namespace(c: &PulpClient, prefix: &str) {
    let page: Page<Value> = c.list(&c.api(container::NAMESPACES), &[("name", prefix.to_string())]).await.unwrap();
    if let Some(ns) = page.results.first() {
        cleanup(c, &[ns["pulp_href"].as_str().unwrap()]).await;
    }
}

/// Sync from the registry of pulp2 through the TUI: a remote and a repository made through the forms, an additive
/// sync, then a mirror sync (with its confirm) after a second push upstream.
#[tokio::test]
async fn container_sync_from_the_pulp2_registry_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let (c, up) = (client(), upstream_client());
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if !caps.supports(Feature::Container) || !caps.has_operation(&RepoKind::Sync.endpoint("sync/"), "post") {
        eprintln!("skipping: the server has no container sync");
        return;
    }
    let prefix = unique("it-ctr-sync");
    let upstream_path = format!("{prefix}/up");
    push(PULP2, 1, &upstream_path, "1");

    let name = format!("{prefix}-s");
    let password = std::env::var("PULP_TUI_TEST_PASSWORD").unwrap_or_else(|_| "password".into());
    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Remotes(RemoteKind::Container)), &name).await;
    run(&mut app, Act::Create, Value::Null);
    let values = [("name", name.as_str()), ("url", &upstream_from_downstream()), ("upstream_name", &upstream_path)];
    fill(&mut app, &[&values[..], &[("username", "admin"), ("password", &password)]].concat());
    settle_tasks(&mut app, &mut rx).await;
    let remotes = app.list.kind.clone();
    open_list(&mut app, &mut rx, remotes, &name).await;
    let remote = row(&app, "name", &name).unwrap_or_else(|| panic!("no remote {name}: {:?}", texts(&app)))["pulp_href"].clone();

    let screen = Kind::Container(ContainerScreen::Repos(RepoKind::Sync));
    open_list(&mut app, &mut rx, screen.clone(), &name).await;
    run(&mut app, Act::Create, Value::Null);
    fill(&mut app, &[("name", &name), ("remote", remote.as_str().unwrap())]);
    settle_tasks(&mut app, &mut rx).await;
    let sync = async |app: &mut App, rx: &mut UnboundedReceiver<Msg>, policy: &str| {
        open_list(app, rx, screen.clone(), &name).await;
        let r = row(app, "name", &name).unwrap_or_else(|| panic!("no repository {name}: {:?}", texts(app)));
        run(app, Act::Sync, r.clone());
        fill(app, &[("policy", policy)]);
        settle(app, rx).await;
        if policy == "mirror" {
            let (lines, typed) = yes(app);
            assert_eq!(typed, None, "retention is unset, so the mirror needs no typed name: {lines:?}");
            assert_eq!(lines[0], "Mirror sync makes the NEW repository version match the upstream exactly:", "{lines:?}");
        }
        settle_tasks(app, rx).await;
        r["pulp_href"].as_str().unwrap().to_string()
    };

    let repo = sync(&mut app, &mut rx, "additive").await;
    assert_eq!(tag_names(&c, &repo).await, ["1"]);
    push(PULP2, 2, &upstream_path, "2");
    sync(&mut app, &mut rx, "mirror").await;
    assert_eq!(tag_names(&c, &repo).await, ["1", "2"]);

    cleanup(&c, &[&repo, remote.as_str().unwrap()]).await;
    drop_namespace(&up, &prefix).await;
}

/// The tag, untag, labels and remove-image actions of the Content screens through the TUI, on an image that `podman
/// push` made. Remove image needs a push repository (`podman push` makes one on older servers only).
#[tokio::test]
async fn content_actions_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-act");
    let path = format!("{prefix}/c");
    push(PULP1, 1, &path, "1");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    let content = async |app: &mut App, rx: &mut UnboundedReceiver<Msg>, kind| {
        let version = latest(&c, &repo).await;
        open_list(app, rx, Kind::Container(ContainerScreen::Content { version, kind }), "").await;
    };

    // Tag the manifest as `extra`: Pulp makes a new version and the screen moves to it.
    content(&mut app, &mut rx, ContentKind::Manifest).await;
    let manifest = app.list.items.first().cloned().unwrap_or_else(|| panic!("no manifest: {:?}", texts(&app)));
    let before = latest(&c, &repo).await;
    run(&mut app, Act::Tag, manifest.clone());
    fill(&mut app, &[("tag", "extra")]);
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!(typed, None, "{lines:?}");
    settle_tasks(&mut app, &mut rx).await;
    assert_eq!(tag_names(&c, &repo).await, ["1", "extra"]);
    let after = latest(&c, &repo).await;
    assert_ne!(before, after, "a new version");
    assert_eq!(app.list.kind, Kind::Container(ContainerScreen::Content { version: after, kind: ContentKind::Manifest }));

    // Untag `extra`; the manifest stays under tag `1`.
    content(&mut app, &mut rx, ContentKind::Tag).await;
    let extra = row(&app, "name", "extra").unwrap_or_else(|| panic!("no tag extra: {:?}", app.list.items));
    run(&mut app, Act::Untag, extra);
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!((typed, lines.len()), (None, 1), "{lines:?}");
    settle_tasks(&mut app, &mut rx).await;
    assert_eq!(tag_names(&c, &repo).await, ["1"]);

    // Labels of tag `1`: set `k=v`, then unset it (older servers have no `set_label/` on content).
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if caps.has_operation(ContentKind::Tag.label_endpoint(), "post") {
        content(&mut app, &mut rx, ContentKind::Tag).await;
        let tag = row(&app, "name", "1").unwrap_or_else(|| panic!("no tag 1: {:?}", app.list.items));
        let labels = async |c: &PulpClient| c.get::<Value>(tag["pulp_href"].as_str().unwrap(), &[]).await.unwrap()["pulp_labels"].clone();
        run(&mut app, Act::Labels, tag.clone());
        fill(&mut app, &[("change", "set"), ("key", "k"), ("value", "v")]);
        settle_tasks(&mut app, &mut rx).await;
        assert_eq!(labels(&c).await, serde_json::json!({ "k": "v" }));
        run(&mut app, Act::Labels, tag.clone());
        fill(&mut app, &[("change", "unset"), ("key", "k")]);
        settle_tasks(&mut app, &mut rx).await;
        assert_eq!(labels(&c).await, serde_json::json!({}));
    } else {
        eprintln!("skipping the labels: the server has no {}", ContentKind::Tag.label_endpoint());
    }

    // Remove image: only a push repository has it.
    if RepoKind::from_href(&repo) == Some(RepoKind::Push) {
        content(&mut app, &mut rx, ContentKind::Manifest).await;
        let manifest = app.list.items.first().cloned().unwrap_or_else(|| panic!("no manifest: {:?}", texts(&app)));
        assert!(app.available_actions(&manifest).contains(&Act::RemoveImage));
        run(&mut app, Act::RemoveImage, manifest);
        settle(&mut app, &mut rx).await;
        let (lines, typed) = yes(&mut app);
        assert_eq!(typed, Some(path.clone()), "the typed name is the repository: {lines:?}");
        settle_tasks(&mut app, &mut rx).await;
        let q = [("repository_version", latest(&c, &repo).await)];
        let left: Page<Value> = c.list(&c.api(ContentKind::Manifest.content_type().path), &q).await.unwrap();
        assert_eq!(left.count, 0, "the latest version has no manifest: {:?}", left.results);
    } else {
        eprintln!("skipping remove image: podman push made a container repository, not a push repository ({repo})");
    }

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// The manifests of the latest version of repository `repo`.
async fn manifest_count(c: &PulpClient, repo: &str) -> u64 {
    let q = [("repository_version", latest(c, repo).await)];
    c.list::<Value>(&c.api(ContentKind::Manifest.content_type().path), &q).await.unwrap().count
}

/// Copy tags into an empty container repository, remove the tag there and add the manifest from the Content screen of
/// the source, all through the TUI. The Add needs a sync source (older servers make a push repository on push, which
/// has no `add/`).
#[tokio::test]
async fn copy_remove_and_add_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    let ops = ["copy_tags/", "remove/", "add/"];
    if !caps.supports(Feature::Container) || ops.iter().any(|o| !caps.has_operation(&RepoKind::Sync.endpoint(o), "post")) {
        eprintln!("skipping: the server has no container copy_tags/, remove/ and add/");
        return;
    }
    let prefix = unique("it-ctr-cp");
    let path = format!("{prefix}/src");
    push(PULP1, 1, &path, "1");
    let src = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    let name = format!("{prefix}-dst");
    let dst = create(&c, RepoKind::Sync.collection(), serde_json::json!({ "name": name }), "/repositories/container/container/").await;

    // Copy the tags of the source: the tag comes with its manifest.
    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Repos(RepoKind::Sync)), &name).await;
    let r = row(&app, "name", &name).unwrap_or_else(|| panic!("no repository {name}: {:?}", app.list.items));
    run(&mut app, Act::CopyContent, r);
    fill(&mut app, &[("what", "tags"), ("source", &src)]);
    settle_tasks(&mut app, &mut rx).await;
    assert_eq!(tag_names(&c, &dst).await, ["1"]);
    assert_eq!(manifest_count(&c, &dst).await, 1, "the tag brings its manifest");

    // Remove the tag from the destination.
    let content = async |app: &mut App, rx: &mut UnboundedReceiver<Msg>, repo: &str, kind| {
        let version = latest(&c, repo).await;
        open_list(app, rx, Kind::Container(ContainerScreen::Content { version, kind }), "").await;
    };
    content(&mut app, &mut rx, &dst, ContentKind::Tag).await;
    let tag = row(&app, "name", "1").unwrap_or_else(|| panic!("no tag 1: {:?}", app.list.items));
    run(&mut app, Act::RemoveContent, tag);
    settle(&mut app, &mut rx).await;
    let (lines, typed) = yes(&mut app);
    assert_eq!(typed, None, "{lines:?}");
    assert_eq!(lines[0], format!("Remove 1 unit(s) from {name} in a new version."), "{lines:?}");
    settle_tasks(&mut app, &mut rx).await;
    assert_eq!(tag_names(&c, &dst).await, Vec::<String>::new());
    assert_eq!(manifest_count(&c, &dst).await, 0, "the tag took the manifest that nothing else uses");

    // Add the manifest from the Content screen of the source.
    if RepoKind::from_href(&src) == Some(RepoKind::Sync) {
        content(&mut app, &mut rx, &src, ContentKind::Manifest).await;
        let manifest = app.list.items.first().cloned().unwrap_or_else(|| panic!("no manifest: {:?}", texts(&app)));
        run(&mut app, Act::AddToRepo, manifest);
        fill(&mut app, &[("target", &dst)]);
        settle_tasks(&mut app, &mut rx).await;
        assert_eq!(manifest_count(&c, &dst).await, 1);
    } else {
        eprintln!("skipping the add: podman push made a push repository, which has no add/ ({src})");
    }

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap(), &dst]).await;
}

/// The manifest signatures (`content/container/signatures/`) of the latest version of repository `repo`.
async fn signatures(c: &PulpClient, repo: &str) -> Vec<Value> {
    let q = [("repository_version", latest(c, repo).await)];
    c.list_all(&c.api(ContentKind::Signature.content_type().path), &q, 10_000).await.unwrap()
}

/// Sign the image of a pushed repository with the test service (`pulp-env.sh container-signing-up`), then, on a push
/// repository, remove the signatures of their key, all through the TUI. The sign form has no `future_base_path`: one
/// distribution serves the repository, so Pulp signs for its base path.
#[tokio::test]
async fn sign_through_the_tui() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if !caps.supports(Feature::Container) || !caps.has_operation(&RepoKind::Sync.endpoint("sign/"), "post") {
        eprintln!("skipping: the server has no container sign/");
        return;
    }
    let services: Page<Value> = c.list(&c.api("signing-services/"), &[("name", "pulp-tui-container-test".to_string())]).await.unwrap();
    let Some(service) = services.results.first().map(|s| s["pulp_href"].as_str().unwrap().to_string()) else {
        eprintln!(
            "skipping: no signing service pulp-tui-container-test (tests/env/pulp-env.sh container-signing-up pulp1; it needs skopeo)"
        );
        return;
    };
    let prefix = unique("it-ctr-sign");
    let path = format!("{prefix}/s");
    push(PULP1, 1, &path, "1");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();
    let kind = RepoKind::from_href(&repo).unwrap_or_else(|| panic!("not a container repository: {repo}"));
    assert!(signatures(&c, &repo).await.is_empty(), "a new push has no signature");

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Repos(kind)), &path).await;
    let r = row(&app, "name", &path).unwrap_or_else(|| panic!("no repository {path}: {:?}", app.list.items));
    run(&mut app, Act::Sign, r);
    settle(&mut app, &mut rx).await;
    assert!(!form_has(&app, "future_base_path"), "one distribution serves the repository");
    assert!(form_has(&app, "service"));
    fill(&mut app, &[("service", &service)]);
    settle_tasks(&mut app, &mut rx).await;
    let signed = signatures(&c, &repo).await;
    assert!(!signed.is_empty(), "the latest version has a signature: {:?}", texts(&app));

    if kind == RepoKind::Push {
        let key_id = signed[0]["key_id"].as_str().unwrap().to_string();
        open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Repos(kind)), &path).await;
        let r = row(&app, "name", &path).unwrap_or_else(|| panic!("no repository {path}: {:?}", app.list.items));
        assert!(app.available_actions(&r).contains(&Act::RemoveSignatures));
        run(&mut app, Act::RemoveSignatures, r);
        fill(&mut app, &[("key_id", &key_id)]);
        settle(&mut app, &mut rx).await;
        let (lines, typed) = yes(&mut app);
        assert_eq!((typed, lines.len()), (None, 1), "{lines:?}");
        settle_tasks(&mut app, &mut rx).await;
        assert_eq!(signatures(&c, &repo).await.len(), 0, "no signature of key {key_id} is left");
    } else {
        eprintln!("skipping remove signatures: podman push made a container repository, not a push repository ({repo})");
    }

    open_list(&mut app, &mut rx, Kind::Container(ContainerScreen::Namespaces), &prefix).await;
    let ns = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no namespace {prefix}: {:?}", app.list.items));
    cleanup(&c, &[ns["pulp_href"].as_str().unwrap()]).await;
}

/// A container repository in a Pulp exporter through the TUI: the repository picker lists it, and an export of its
/// latest version completes with a TOC file.
#[tokio::test]
async fn a_container_repository_is_exported_with_a_pulp_exporter() {
    if !live_enabled() {
        return;
    }
    let c = client();
    let (mut app, mut rx) = app().await;
    if !app.conn.as_ref().unwrap().caps.supports(Feature::Container) {
        eprintln!("skipping: the server has no pulp_container plugin");
        return;
    }
    let prefix = unique("it-ctr-exp");
    let path = format!("{prefix}/e");
    push(PULP1, 1, &path, "1");
    let repo = pushed(&c, &path).await["repository"].as_str().unwrap().to_string();

    open_list(&mut app, &mut rx, Kind::PulpExporters, &prefix).await;
    run(&mut app, Act::Create, Value::Null);
    load_choices(&mut app, &mut rx, "repositories").await;
    let Some(Modal::Form { form, .. }) = &app.modal else { panic!("no form: {:?}", texts(&app)) };
    let options = form.fields.iter().find(|f| f.key == "repositories").and_then(|f| f.options.clone()).unwrap_or_default();
    assert!(options.iter().any(|o| o.value == repo && o.label == path), "the picker lists {path}: {options:?}");
    let dir = format!("/var/lib/pulp/exports/{prefix}");
    fill(&mut app, &[("name", &prefix), ("path", &dir), ("repositories", &repo)]);
    settle(&mut app, &mut rx).await;
    let exporter = row(&app, "name", &prefix).unwrap_or_else(|| panic!("no exporter {prefix}: {:?}", texts(&app)));
    let exporter_href = exporter["pulp_href"].as_str().unwrap().to_string();

    run(&mut app, Act::Export, exporter);
    settle(&mut app, &mut rx).await; // the repositories and the last export are read before the form
    fill(&mut app, &[]);
    settle(&mut app, &mut rx).await;
    let Some(Modal::Text { title, lines, .. }) = app.modal.take() else { panic!("no export result: {:?}", texts(&app)) };
    assert_eq!(title, format!("Export of {prefix}"), "{lines:?}");
    let exports: Page<Value> = c.list(&format!("{exporter_href}exports/"), &[]).await.unwrap();
    let toc = exports.results.first().unwrap_or_else(|| panic!("no export: {lines:?}"))["toc_info"]["file"].as_str().unwrap().to_string();
    assert_eq!(lines[0], format!("TOC: {toc}"));
    assert!(toc.starts_with(&format!("{dir}/")), "{toc}");

    cleanup(&c, &[&exporter_href]).await;
    drop_namespace(&c, &prefix).await;
}

/// Pulp-native replication copies a container distribution from pulp2 to pulp1: the distribution and the tag of its
/// repository arrive. The replicated remote has no credentials, so the downstream sync pulls from pulp2 anonymously.
#[tokio::test]
async fn native_replication_copies_container_distributions() {
    if !live_enabled() {
        return;
    }
    let (dst, up) = (client(), upstream_client());
    let (mut app, mut rx) = app().await;
    let caps = app.conn.as_ref().unwrap().caps.clone();
    if !caps.supports(Feature::Container) || !caps.supports(Feature::NativeReplication) {
        eprintln!("skipping: the server has no pulp_container plugin or no native replication");
        return;
    }
    let prefix = unique("it-ctr-rep");
    let path = format!("{prefix}/rep");
    push(PULP2, 1, &path, "1");
    let upstream_href = upstream_pulp(&dst, &caps, &prefix).await;

    app.list.kind = Kind::UpstreamPulps;
    let item: Value = dst.get(&upstream_href, &[]).await.unwrap();
    run(&mut app, Act::Replicate, item);
    yes(&mut app);
    settle(&mut app, &mut rx).await;
    let Some(Modal::Text { title, lines, .. }) = app.modal.take() else { panic!("no result: {:?}", texts(&app)) };
    assert_eq!(title, format!("Replication of {prefix}"), "{lines:?}");

    let d = pushed(&dst, &path).await;
    // Pulp replicates a distribution that serves one repository version (or, on older servers, follows the repository).
    let version = match (d["repository_version"].as_str(), d["repository"].as_str()) {
        (Some(v), _) => v.to_string(),
        (None, Some(r)) => latest(&dst, r).await,
        _ => panic!("distribution {path} serves nothing: {d}"),
    };
    let tags: Vec<Value> = dst.list_all(&dst.api("content/container/tags/"), &[("repository_version", version)], 100).await.unwrap();
    let names: Vec<&str> = tags.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["1"], "the replicated repository has the tag");

    cleanup(&dst, &[&upstream_href]).await;
    drop_namespace(&dst, &prefix).await;
    drop_namespace(&up, &prefix).await;
}
