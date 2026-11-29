//! pulp_container against a live Pulp: a `podman push` of the fixture image, then the read-only container screens
//! (repositories, versions, tags and manifests, distributions with the registry path, namespaces, Inspect).

mod common;

use common::*;
use pulp_tui::pulp::client::Page;
use pulp_tui::pulp::container::{ContentKind, DistKind, RepoKind};
use pulp_tui::pulp::{Feature, PulpClient};
use pulp_tui::tui::actions::run;
use pulp_tui::tui::app::{Modal, Screen};
use pulp_tui::tui::kinds::{Act, Kind};
use pulp_tui::tui::kinds_container::ContainerScreen;
use serde_json::Value;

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
