//! pulp_container actions: the container screens and the container rows of the Versions screen.

use super::app::App;
use super::kinds::{Act, Kind, s};
use super::kinds_container::ContainerScreen;
use crate::pulp::container::ContentKind;
use serde_json::Value;

pub fn run(app: &mut App, screen: ContainerScreen, act: Act, item: Value) {
    match (screen, act) {
        // `app.last_repo` stays: it names RPM, File and Deb repositories only.
        (ContainerScreen::Repos(_), Act::Versions) => app.push(Kind::Versions(Some((s(&item, "pulp_href"), s(&item, "name"))))),
        (ContainerScreen::Repos(_), Act::Content) => match item["latest_version_href"].as_str() {
            Some(v) => open_tags(app, v.into()),
            None => app.error("repository has no versions"),
        },
        _ => {}
    }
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
}
