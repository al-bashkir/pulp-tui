//! pulp_container actions: the container screens and the container rows of the Versions screen.

use super::actions::{
    ap, caps, confirm_mirror, follow, goes_lines, latest_goes, remote_fields, remote_policies, repair, repo_body, retain_keep,
    retained_away, save_remote, served_by, show_new_version, submit, sync_history, tuning_fields, url_change_lines, version_compare,
    version_delete_dialog,
};
use super::app::{App, Ctx};
use super::form::{Field, FieldKind, Form, Source, format_labels, parse_labels};
use super::kinds::{Act, Kind, s, short};
use super::kinds_container::{ContainerPick, ContainerScreen};
use crate::pulp::client::Page;
use crate::pulp::container::{self, ContentKind, DistKind, RemoteKind, RepoKind};
use crate::pulp::ops::{self, repo_of_version, version_number};
use crate::pulp::{Capabilities, Mutation, PulpClient};
use anyhow::anyhow;
use serde_json::{Value, json};
use std::future::Future;

pub fn run(app: &mut App, screen: ContainerScreen, act: Act, item: Value) {
    match screen {
        ContainerScreen::Repos(kind) => repo_action(app, kind, act, item),
        ContainerScreen::Remotes(kind) => remote_action(app, kind, act, item),
        ContainerScreen::Distributions(kind) => dist_action(app, kind, act, item),
        ContainerScreen::Namespaces => namespace_action(app, act, item),
        ContainerScreen::Content { version, kind } => content_action(app, version, kind, act, item),
    }
}

/// An action on a container repository: the screen's own, else the create, edit or delete.
fn repo_action(app: &mut App, kind: RepoKind, act: Act, item: Value) {
    match (kind, act) {
        // `app.last_repo` stays: it names RPM, File and Deb repositories only.
        (_, Act::Versions) => app.push(Kind::Versions(Some((s(&item, "pulp_href"), s(&item, "name"))))),
        (_, Act::Content) => open_content(app, &item),
        (RepoKind::Sync, Act::Sync) => repo_sync(app, item),
        (_, Act::Sign) => sign(app, item),
        (RepoKind::Push, Act::RemoveSignatures) => remove_signatures(app, item),
        (_, Act::SyncHistory) => sync_history(app, s(&item, "pulp_href"), s(&item, "name")),
        (RepoKind::Sync, Act::CopyContent) => copy_content(app, item),
        (_, act) => repo_change(app, kind, act, item),
    }
}

/// The tags of the latest version of repository `item`.
fn open_content(app: &mut App, item: &Value) {
    match item["latest_version_href"].as_str() {
        Some(v) => open_tags(app, v.into()),
        None => app.error("repository has no versions"),
    }
}

/// An action on a unit of a container Content screen that shows `version`.
fn content_action(app: &mut App, version: String, kind: ContentKind, act: Act, item: Value) {
    match act {
        Act::Tag => tag_form(app, version, s(&item, "digest")),
        Act::Untag => untag(app, version, s(&item, "name")),
        Act::RemoveImage => remove_image(app, version, s(&item, "digest")),
        Act::Labels => labels_form(app, kind, s(&item, "pulp_href")),
        Act::RemoveContent => remove_content(app, version, marked_or_current(app, &item)),
        Act::AddToRepo => add_to_repo(app, marked_or_current(app, &item)),
        _ => {}
    }
}

/// The marked units of the screen, else the unit under the cursor.
fn marked_or_current(app: &App, item: &Value) -> Vec<String> {
    match app.list.marked.is_empty() {
        true => vec![s(item, "pulp_href")],
        false => app.list.marked.iter().cloned().collect(),
    }
}

/// The "not supported by this server" message when the server has no POST on `path` of the sync repository.
fn missing_operation(app: &App, what: &str, path: &str) -> Option<String> {
    let endpoint = RepoKind::Sync.endpoint(path);
    caps(app).filter(|c| !c.has_operation(&endpoint, "post")).map(|_| format!("not supported by this server: {what} ({endpoint})"))
}

/// Run `go` with the repository of `version` after a confirm: `head(name)` first, then a NOTE when `version` is not
/// the latest (Pulp makes the new version from the latest one) and the lines of `goes_lines` when the new version makes
/// Pulp delete the current one. The confirm is typed (the repository name) when `typed` or when a version goes.
fn confirm_on_latest(
    app: &mut App,
    version: String,
    title: String,
    head: impl FnOnce(&str) -> Vec<String> + Send + 'static,
    typed: bool,
    go: impl FnOnce(&mut App, container::Repo) + Send + 'static,
) {
    let href = repo_of_version(&version);
    app.job(format!("read repository {}", short(&href)), move |ctx| async move {
        let repo = container::Repo::parse(&href).ok_or_else(|| anyhow!("not a container repository: {href}"))?;
        let r: Value = ctx.client.get(&href, &[]).await?;
        let (name, latest) = (s(&r, "name"), s(&r, "latest_version_href"));
        let mut lines = head(&name);
        if latest != version {
            let (now, shown) = (version_number(&latest), version_number(&version));
            lines.push(format!("NOTE: this changes the LATEST version {now} of {name}, not the version {shown} shown here."));
        }
        let goes = latest_goes(&ctx, &r, 1).await?;
        lines.extend(goes.into_iter().flat_map(|retain| goes_lines(&name, retain, "The content that leaves the new version")));
        ap(move |app| {
            let go = move |app: &mut App| go(app, repo);
            if typed || goes.is_some() { app.confirm_danger(title, lines, &name, go) } else { app.confirm(title, lines, go) }
        })
    });
}

/// Send `send` (a request that makes a new version of the repository of `version`), follow its task and move the Content
/// screen that shows `version` to the new version. `label`: the task; `what`: the notice; `none`: the notice when the
/// task makes no version (Pulp changed nothing).
fn new_version<Fut>(
    app: &mut App,
    version: String,
    (label, what, none): (String, String, String),
    send: impl FnOnce(PulpClient) -> Fut + Send + 'static,
) where
    Fut: Future<Output = anyhow::Result<Mutation>> + Send + 'static,
{
    app.job(label.clone(), move |ctx| async move {
        let m = send(ctx.client.clone()).await?;
        ap(move |app| {
            follow(app, m, label, move |app, t| match t.created_matching("/versions/") {
                Some(new) => show_new_version(app, &version, new, &what),
                None => app.ok(none),
            })
        })
    });
}

/// The notices of a request that removes something (Pulp refuses it when the latest version lacks it).
fn removal(label: String, what: String) -> (String, String, String) {
    let none = format!("{label}: no new version (the latest version lacks it)");
    (label, what, none)
}

/// The Tag form of manifest `digest`, then the confirm.
fn tag_form(app: &mut App, version: String, digest: String) {
    let tag = Field::text("tag", "Tag").required().help("a tag of this name on another manifest moves to this one");
    app.form(Form::new(format!("Tag manifest {digest:.19}"), vec![tag]), move |app, f| {
        let (tag, digest, version) = (f.get("tag").to_string(), digest.clone(), version.clone());
        let head = {
            let (tag, digest) = (tag.clone(), digest.clone());
            move |repo: &str| vec![format!("Tag manifest {digest:.19} as {tag} in a new version of {repo}.")]
        };
        let none = format!("tagged {tag}: no new version (the latest version has it already)");
        let notices = (format!("tag {tag}"), format!("tagged {tag}"), none);
        let a = container::Action::Tag { tag, digest };
        confirm_on_latest(app, version.clone(), "Tag manifest".into(), head, false, move |app, repo| {
            new_version(app, version, notices, move |c| async move { Ok(container::send(&c, &repo, &a).await?) })
        });
        Ok(())
    });
}

fn untag(app: &mut App, version: String, tag: String) {
    let head = {
        let tag = tag.clone();
        move |repo: &str| vec![format!("Remove tag {tag} from {repo} in a new version; the manifest stays.")]
    };
    confirm_on_latest(app, version.clone(), "Remove tag".into(), head, false, move |app, repo| {
        let notices = removal(format!("untag {tag}"), format!("removed tag {tag}"));
        let a = container::Action::Untag { tag };
        new_version(app, version, notices, move |c| async move { Ok(container::send(&c, &repo, &a).await?) })
    });
}

/// Remove image `digest` from a push repository: the typed repository name first (it removes more than the manifest).
fn remove_image(app: &mut App, version: String, digest: String) {
    let head = {
        let digest = digest.clone();
        move |repo: &str| {
            vec![
                format!("Remove image {digest:.19} from push repository {repo} in a new version:"),
                "the manifest, its tags and signatures, and the blobs and manifests that nothing else in the version uses.".into(),
            ]
        }
    };
    confirm_on_latest(app, version.clone(), "Remove image".into(), head, true, move |app, repo| {
        let container::Repo::Push(push) = repo else { return app.error("remove image needs a push repository") };
        let notices = removal(format!("remove image {digest:.19}"), format!("removed image {digest:.19}"));
        let a = container::PushAction::RemoveImage { digest };
        new_version(app, version, notices, move |c| async move { Ok(container::send_push(&c, &push, &a).await?) })
    });
}

/// The Sign form of repository `item`. A job first counts the distributions of the repository: with exactly one, Pulp
/// signs for its base path and refuses `future_base_path`; with any other count Pulp needs it.
fn sign(app: &mut App, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    let Some(repo) = container::Repo::parse(&href) else { return };
    let endpoint = repo.kind().endpoint("sign/");
    if caps(app).is_some_and(|c| !c.has_operation(&endpoint, "post")) {
        return app.error(format!("not supported by this server: container sign ({endpoint})"));
    }
    let has_service = item["manifest_signing_service"].is_string();
    app.job(format!("read the distributions of {name}"), move |ctx| async move {
        let q = [("repository", href), ("fields", "base_path".into()), ("limit", "1".into())];
        let page: Page<Value> = ctx.client.list(&ctx.client.api(DistKind::Container.collection()), &q).await?;
        let one = (page.count == 1).then(|| page.results.first().map(|d| s(d, "base_path"))).flatten();
        ap(move |app| {
            app.form(sign_form(&name, has_service, one.as_deref()), move |app, f| {
                let tags = f.get("tags").split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
                let service = f.opt("service").map(String::from);
                let a = container::Action::Sign(container::Sign {
                    service,
                    future_base_path: f.opt("future_base_path").map(String::from),
                    tags,
                });
                let repo = repo.clone();
                submit(app, format!("sign {name}"), move |c| async move { Ok(container::send(&c, &repo, &a).await?) });
                Ok(())
            })
        })
    });
}

/// `has_service`: the repository has a signing service already. `one`: the base path of its one distribution.
fn sign_form(name: &str, has_service: bool, one: Option<&str>) -> Form {
    let mut service = Field::pick("service", "Manifest signing service", Source::SigningServices);
    service = if has_service { service.help("empty = the service of the repository") } else { service.required() };
    let mut fields = vec![service, Field::text("tags", "Tags").help("comma-separated; empty = all tags")];
    if one.is_none() {
        let help = "the base path that the signatures are made for; Pulp needs it unless one distribution serves the repository";
        fields.insert(1, Field::text("future_base_path", "Future base path").required().help(help));
    }
    let form = Form::new(format!("Sign images of {name}"), fields);
    match one {
        Some(path) => form.note(format!("Pulp signs for {path}, the base path of its one distribution.")),
        None => form,
    }
}

/// Remove the signatures of one key from a push repository, in a new version of its latest version.
fn remove_signatures(app: &mut App, item: Value) {
    let Some(latest) = item["latest_version_href"].as_str().map(String::from) else { return app.error("repository has no versions") };
    let form = Form::new(
        "Remove signatures",
        vec![Field::text("key_id", "Key id").required().help("the key that made them (see the key_id column of the signatures)")],
    );
    app.form(form, move |app, f| {
        let key_id = f.get("key_id").to_string();
        let head = {
            let key_id = key_id.clone();
            move |repo: &str| vec![format!("Remove the signatures of key {key_id} from {repo} in a new version.")]
        };
        let notices = removal(format!("remove signatures of {key_id}"), format!("removed the signatures of {key_id}"));
        let (version, a) = (latest.clone(), container::PushAction::RemoveSignatures { key_id });
        confirm_on_latest(app, latest.clone(), "Remove signatures".into(), head, false, move |app, repo| {
            let container::Repo::Push(push) = repo else { return app.error("remove signatures needs a push repository") };
            new_version(app, version, notices, move |c| async move { Ok(container::send_push(&c, &push, &a).await?) })
        });
        Ok(())
    });
}

/// Remove `units` from the latest version of the repository of `version`: Pulp removes them with what only they use
/// (pulp_container `recursive_remove_content`: a removed tag takes its manifest, a removed list its manifests, each with
/// its blobs and signatures; a manifest that a remaining tag or list names stays, also when it is one of `units`).
fn remove_content(app: &mut App, version: String, units: Vec<String>) {
    if let Some(e) = missing_operation(app, "container remove", "remove/") {
        return app.error(e);
    }
    let n = units.len();
    let head = move |repo: &str| {
        vec![
            format!("Remove {n} unit(s) from {repo} in a new version."),
            "Pulp also removes what only the removed units use: the manifest of a removed tag or the manifests of a removed list, with their blobs and signatures.".into(),
            "A manifest that a remaining tag or list names stays.".into(),
        ]
    };
    let label = format!("remove {n} unit(s)");
    let none =
        format!("{label}: no new version; Pulp removed nothing: a remaining tag or list names each unit, or the latest version lacks it");
    let notices = (label, format!("removed {n} unit(s)"), none);
    confirm_on_latest(app, version.clone(), "Remove content".into(), head, false, move |app, repo| {
        let container::Repo::Sync(repo) = repo else { return app.error("a push repository has no remove/: remove an image instead") };
        let a = container::SyncAction::Remove(units);
        new_version(app, version, notices, move |c| async move { Ok(container::send_sync(&c, &repo, &a).await?) })
    });
}

/// The Add form: `units` go to a sync repository, each with the content that it needs.
fn add_to_repo(app: &mut App, units: Vec<String>) {
    if let Some(e) = missing_operation(app, "container add", "add/") {
        return app.error(e);
    }
    let target = Field::pick("target", "Target repository", Source::Container(ContainerPick::Repos)).required();
    let form = Form::new(format!("Add {} unit(s) to another container repository", units.len()), vec![target]);
    app.form(form, move |app, f| {
        let repo = match container::Repo::parse(f.get("target")) {
            Some(container::Repo::Sync(r)) => r,
            Some(container::Repo::Push(_)) => return Err("a push repository has no add/: pick a container repository".into()),
            None => return Err("pick a container repository".into()),
        };
        add_run(app, repo, units.clone());
        Ok(())
    });
}

fn add_run(app: &mut App, repo: container::SyncRepo, units: Vec<String>) {
    let (kind, n) = (app.list.kind.clone(), units.len());
    let label = format!("add {n} unit(s) to {}", short(repo.href()));
    app.job(label.clone(), move |ctx| async move {
        let name = s(&ctx.client.get::<Value>(repo.href(), &[("fields", "name".into())]).await?, "name");
        let m = container::send_sync(&ctx.client, &repo, &container::SyncAction::Add(units)).await?;
        ap(move |app| {
            follow(app, m, label, move |app, t| {
                // Only after success: on a failure the operator keeps the marks.
                if app.list.kind == kind {
                    app.list.marked.clear();
                }
                let made = t
                    .created_matching("/versions/")
                    .map_or("no new version (it has them already)".into(), |v| format!("version {}", version_number(&v)));
                app.ok(format!("added {n} unit(s) to {name}: {made}"));
            })
        })
    });
}

/// The Copy form of sync repository `item`: tags or manifests of another repository, or of one of its versions.
fn copy_content(app: &mut App, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    let Some(container::Repo::Sync(repo)) = container::Repo::parse(&href) else { return };
    let caps = caps(app);
    let types = caps.as_deref().and_then(|c| c.field_enum("ManifestCopy", "media_types")).map(<[String]>::to_vec);
    let list = "comma-separated; empty = all";
    let mut fields = vec![
        Field::new("what", "Copy", FieldKind::Choice(vec!["tags".into(), "manifests".into()])),
        Field::pick("source", "Source repository", Source::Container(ContainerPick::Repos)).required(),
        Field::text("number", "Source version").help("empty = the source's latest version"),
        Field::text("names", "Tag names").help("tags, comma-separated; empty = all"),
        Field::text("digests", "Manifest digests").help(list),
    ];
    if caps.as_deref().is_none_or(|c| c.has_field("ManifestCopy", "media_types")) {
        let help = types.iter().fold(list.to_string(), |h, t| format!("{h}; Pulp takes: {}", t.join(", ")));
        fields.push(Field::text("media_types", "Media types").help(&help));
    }
    let form = Form::new(format!("Copy content into {name}"), fields)
        .note("Creates a new version of the target; the tags (or manifests) come with what they need.");
    app.form(form, move |app, f| {
        let action = copy_action(f, types.as_deref())?;
        let (path, _) = action.request();
        if let Some(e) = missing_operation(app, "container copy", path) {
            return Err(e);
        }
        let (label, repo) = (format!("copy {} into {name}", f.get("what")), repo.clone());
        submit(app, label, move |c| async move { Ok(container::send_sync(&c, &repo, &action).await?) });
        Ok(())
    });
}

/// The source of the Copy form: the whole repository, or one version of it when `number` is filled.
fn copy_from(f: &Form) -> Result<container::CopyFrom, String> {
    let source = f.get("source");
    match f.opt("number") {
        None => Ok(container::CopyFrom::Repository(source.into())),
        Some(n) => match n.parse::<u64>() {
            Ok(n) => Ok(container::CopyFrom::Version(format!("{source}versions/{n}/"))),
            Err(_) => Err("Source version: a version number, e.g. 3".into()),
        },
    }
}

/// The comma separated items of field `key`, trimmed, without the empty ones.
fn comma_list(f: &Form, key: &str) -> Vec<String> {
    f.get(key).split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()
}

/// The copy that the Copy form asks for. `types`: the media types that Pulp takes (None: not known, any goes).
fn copy_action(f: &Form, types: Option<&[String]>) -> Result<container::SyncAction, String> {
    let from = copy_from(f)?;
    let (names, digests, media_types) = (comma_list(f, "names"), comma_list(f, "digests"), comma_list(f, "media_types"));
    if f.get("what") == "tags" {
        return match digests.is_empty() && media_types.is_empty() {
            true => Ok(container::SyncAction::CopyTags { names, from }),
            false => Err("digests and media types are for manifests: leave them empty to copy tags".into()),
        };
    }
    if !names.is_empty() {
        return Err("tag names are for tags: leave them empty to copy manifests".into());
    }
    if let Some((t, known)) = types.and_then(|k| media_types.iter().find(|t| !k.contains(t)).map(|t| (t, k))) {
        return Err(format!("unknown media type {t}: Pulp takes {}", known.join(", ")));
    }
    Ok(container::SyncAction::CopyManifests { digests, media_types, from })
}

/// The Labels form of the unit `href`: set a label (key and value) or unset it (key).
fn labels_form(app: &mut App, kind: ContentKind, href: String) {
    let endpoint = kind.label_endpoint();
    if caps(app).is_some_and(|c| !c.has_operation(endpoint, "post")) {
        return app.error(format!("not supported by this server: labels on container {} ({endpoint})", kind.content_type().label));
    }
    let fields = vec![
        Field::new("change", "Change", FieldKind::Choice(vec!["set".into(), "unset".into()])),
        Field::text("key", "Key").required(),
        Field::text("value", "Value").help("set: the value of the label; unset: not used"),
    ];
    app.form(Form::new(format!("Labels of {}", short(&href)), fields), move |app, f| {
        let (change, key, value) = (f.get("change").to_string(), f.get("key").to_string(), f.get("value").to_string());
        let set = change == "set";
        if set && value.is_empty() {
            return Err("Value is required to set a label".into());
        }
        let (label, href) = (format!("label {key} {change} on {}", short(&href)), href.clone());
        submit(app, label, move |c| async move { Ok(ops::set_label(&c, &href, &key, set.then_some(value.as_str())).await?) });
        Ok(())
    });
}

/// Form of a new namespace. `labels` is `pulp_labels`: it stays only when the server's schema has it.
fn namespace_form(caps: Option<&Capabilities>) -> Form {
    let mut fields = vec![Field::text("name", "Name").required()];
    if caps.is_none_or(|c| c.has_field("container.ContainerNamespace", "pulp_labels")) {
        fields.push(Field::text("labels", "Labels (k=v,...)"));
    }
    Form::new("New namespace", fields)
}

/// Create or delete of a namespace; Pulp has no edit.
fn namespace_action(app: &mut App, act: Act, item: Value) {
    let name = s(&item, "name");
    match act {
        Act::Create => app.form(namespace_form(caps(app).as_deref()), |app, f| {
            let body = repo_body(f, false)?;
            let label = format!("create namespace {}", f.get("name"));
            submit(app, label, move |c| async move { Ok(c.post(&c.api(container::NAMESPACES), &body).await?) });
            Ok(())
        }),
        Act::Delete => app.job(format!("impact of deleting namespace {name}"), move |ctx| async move {
            let impact = container::namespace_impact(&ctx.client, &ctx.caps, &item).await?;
            let lines = namespace_delete_lines(&name, &impact);
            let href = s(&item, "pulp_href");
            ap(move |app| {
                app.confirm_danger(format!("Delete namespace {name}"), lines, &name.clone(), move |app| {
                    submit(app, format!("delete namespace {name}"), move |c| async move { Ok(c.delete(&href).await?) })
                })
            })
        }),
        _ => {}
    }
}

/// The confirm lines of a namespace delete: everything that goes with it; a line with 0 is left out.
fn namespace_delete_lines(name: &str, i: &container::NamespaceImpact) -> Vec<String> {
    let names = |v: &[String]| v.join(", ");
    let repos: Vec<String> =
        i.repositories.iter().map(|g| if g.kind == RepoKind::Push { format!("{} (push)", g.name) } else { g.name.clone() }).collect();
    let counted = |what: &str, v: &[String]| (!v.is_empty()).then(|| format!("  {} {what}: {}", v.len(), names(v)));
    [Some(format!("Delete namespace {name} and everything in it:"))]
        .into_iter()
        .chain([
            counted("distribution(s)", &i.distributions),
            counted("pull-through distribution(s)", &i.pull_through),
            counted("distribution(s) in other namespaces or hidden from you, linked to its pull-through distributions", &i.linked),
            counted("repository(ies) that go with their distribution", &repos),
        ])
        .chain([Some("Pulp cannot undo this.".to_string())])
        .flatten()
        .collect()
}

/// URL schemes of a registry.
const REGISTRY: &[&str] = &["http", "https"];

/// The form keys of the tag filters: `includes`/`excludes`, or `include_tags`/`exclude_tags` on a server whose
/// remote schema has no `includes` (pulp_container 2.27 and older).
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
fn repo_change(app: &mut App, kind: RepoKind, act: Act, item: Value) {
    match (kind, act) {
        (_, Act::Edit) | (RepoKind::Sync, Act::Create) => repo_save(app, kind, act == Act::Edit, item),
        (RepoKind::Sync, Act::Delete) => repo_delete(app, s(&item, "pulp_href"), s(&item, "name")),
        _ => {}
    }
}

/// The form of a create, or an edit of `item`; a retention that would delete versions asks the typed name first.
fn repo_save(app: &mut App, kind: RepoKind, edit: bool, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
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

/// Delete of a sync repository after its impact and the typed name.
fn repo_delete(app: &mut App, href: String, name: String) {
    app.job(format!("impact of deleting {name}"), move |ctx| async move {
        let lines = repo_delete_lines(&ctx, &href, &name).await?;
        ap(move |app| {
            app.confirm_danger(format!("Delete repository {name}"), lines, &name.clone(), move |app| {
                submit(app, format!("delete repository {name}"), move |c| async move { Ok(c.delete(&href).await?) })
            })
        })
    })
}

/// Form of a sync: the remote (empty = the default remote), the policy and, when the server has it, `signed_only`.
fn sync_form(caps: Option<&Capabilities>, name: &str) -> Form {
    let remote = Source::Container(ContainerPick::Remotes(RemoteKind::Container));
    let mut fields = vec![
        Field::pick("remote", "Remote", remote).help("empty = the repository's default remote"),
        Field::new("policy", "Sync policy", FieldKind::Choice(vec!["additive".into(), "mirror".into()])),
    ];
    if caps.is_none_or(|c| c.has_field("ContainerRepositorySyncURL", "signed_only")) {
        let help = "on = sync only the manifests that have a signature";
        fields.push(Field::new("signed_only", "Signed only", FieldKind::Bool).value("false").help(help));
    }
    Form::new(format!("Sync {name}"), fields)
}

/// Sync a container repository. A mirror sync asks first (`confirm_mirror`); without a picked remote the repository
/// needs a default remote.
fn repo_sync(app: &mut App, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    let Some(container::Repo::Sync(repo)) = container::Repo::parse(&href) else { return };
    if let Some(e) = missing_operation(app, "container sync", "sync/") {
        return app.error(e);
    }
    let has_default = item["remote"].is_string();
    app.form(sync_form(caps(app).as_deref(), &name), move |app, f| {
        let remote = f.opt("remote").map(str::to_string);
        if remote.is_none() && !has_default {
            return Err(format!("{name} has no default remote: pick a remote, or set the default remote with Edit"));
        }
        let policy = f.get("policy").to_string();
        let action = container::SyncAction::Sync {
            remote,
            mirror: policy == "mirror",
            signed_only: f.changed("signed_only").then(|| f.bool("signed_only")),
        };
        let (repos, label, repo) = (vec![href.clone()], format!("sync {name} ({policy})"), repo.clone());
        let go = move |app: &mut App| {
            submit(app, label, move |c| async move { Ok(container::send_sync(&c, &repo, &action).await?) });
        };
        confirm_mirror(app, &policy, repos, None, go);
        Ok(())
    });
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

/// The Serve choices of the container distribution form.
const MODES: [&str; 3] = ["repository (latest)", "one version", "none"];

/// What a container distribution form binds the distribution to.
enum Bind {
    Nothing,
    /// The latest version of the repository (href), also the later ones.
    Latest(String),
    /// Version `n` (`None`: the latest version now) of the repository (href).
    Version(String, Option<i64>),
}

fn dist_action(app: &mut App, kind: DistKind, act: Act, item: Value) {
    let (href, name) = (s(&item, "pulp_href"), s(&item, "name"));
    match act {
        Act::Create | Act::Edit => {
            let edit = act == Act::Edit;
            let form = dist_form(kind, caps(app).as_deref(), edit.then_some(&item));
            let marked = kind.marked_path(&item).map(String::from);
            app.form(form, move |app, f| {
                let b = dist_body(f, edit)?;
                keep_marker(&b, marked.as_deref())?;
                let bind = if kind == DistKind::Container { dist_bind(f, edit)? } else { None };
                let label = format!("{} distribution {}", if edit { "update" } else { "create" }, f.get("name"));
                dist_save(app, kind, edit.then(|| (href.clone(), name.clone())), b, bind, label);
                Ok(())
            });
        }
        Act::Delete => app.job(format!("impact of deleting distribution {name}"), move |ctx| async move {
            let lines = dist_delete_lines(&ctx, kind, &href).await?;
            ap(move |app| {
                app.confirm_danger(format!("Delete distribution {name}"), lines, &name.clone(), move |app| {
                    submit(app, format!("delete distribution {name}"), move |c| async move { Ok(c.delete(&href).await?) })
                })
            })
        }),
        _ => {}
    }
}

/// Form of a distribution of `kind`; `item` is the distribution being edited (none on create). A field stays only when
/// the server's schema has it; `labels` is `pulp_labels` and the binding fields make `repository` and
/// `repository_version`, so they stay.
fn dist_form(kind: DistKind, caps: Option<&Capabilities>, item: Option<&Value>) -> Form {
    let v = item.cloned().unwrap_or(Value::Null);
    let marked = kind.marked_path(&v);
    let mut fields = vec![Field::text("name", "Name").required().value(s(&v, "name"))];
    // Pulp refuses to change a base path that the marker label keeps.
    fields.extend(marked.is_none().then(|| Field::text("base_path", "Base path").required().value(s(&v, "base_path"))));
    match kind {
        DistKind::Container => fields.extend(binding_fields(&v, item.is_some())),
        DistKind::PullThrough => fields.extend(pull_through_fields(&v, item.is_none())),
    }
    let flag = |k: &str, label: &str, help: &str| {
        Field::new(k, label, FieldKind::Bool).value(if v[k] == true { "true" } else { "false" }).help(help)
    };
    fields.extend([
        flag("private", "Private", "only users with the pull permission can pull"),
        flag("hidden", "Hidden", "not listed by the content app"),
        Field::text("description", "Description").value(s(&v, "description")),
        Field::text("labels", "Labels (k=v,...)").value(format_labels(&v["pulp_labels"])),
    ]);
    let kept = |k: &str| matches!(k, "mode" | "repository" | "number" | "labels") || caps.is_none_or(|c| c.has_field(kind.schema(), k));
    fields.retain(|f| kept(&f.key));
    let title = if item.is_some() { format!("Edit distribution {}", s(&v, "name")) } else { format!("New {} distribution", kind.label()) };
    // No guard field: the serializer field names a route that does not exist, so Pulp refuses every guard href (2.22.8,
    // 2.27.0, 2.30.1), and its validate() sets the default content-redirect guard when the request has none.
    let form = Form::new(title, fields).note(
        "Content guard: Pulp sets its own content-redirect guard on this distribution and resets it on every edit; its API refuses another guard (a route mismatch in pulp_container).",
    );
    match marked {
        Some(p) => {
            form.note(format!("Base path: {p}. Pulp keeps it in the label {} and does not let it change.", container::PULL_THROUGH_LABEL))
        }
        None => form,
    }
}

/// Refuse the request body `b` when its labels drop or change the marker label of a pull-through distribution whose base
/// path is `marked`: Pulp takes that PATCH, and then finds no distribution for the pulls.
fn keep_marker(b: &Value, marked: Option<&str>) -> Result<(), String> {
    let label = container::PULL_THROUGH_LABEL;
    match (marked, b.get("pulp_labels")) {
        (Some(p), Some(l)) if l[label] != p => {
            Err(format!("keep the label {label}={p}: Pulp finds this distribution by it; without it, pulls through {p} stop"))
        }
        _ => Ok(()),
    }
}

/// The Serve, Repository and Version number fields of a container distribution `v` (`edit`: it exists).
fn binding_fields(v: &Value, edit: bool) -> [Field; 3] {
    let mode = match (v["repository"].is_string(), v["repository_version"].is_string()) {
        (false, true) => MODES[1],
        (false, false) if edit => MODES[2],
        _ => MODES[0],
    };
    [
        Field::new("mode", "Serve", FieldKind::Choice(MODES.map(String::from).to_vec())).value(mode),
        Field::pick("repository", "Repository", Source::Container(ContainerPick::Repos))
            .help("required unless Serve = none; empty on edit = keep the binding (a change of Serve or number needs it)"),
        Field::new("number", "Version number", FieldKind::Number).help("one version: empty = latest version"),
    ]
}

/// The Remote and Distributions fields of a pull-through distribution `v`; the remote is `required` on create.
fn pull_through_fields(v: &Value, required: bool) -> [Field; 2] {
    let remote = Field::pick("remote", "Remote", Source::Container(ContainerPick::Remotes(RemoteKind::PullThrough))).value(s(v, "remote"));
    let made: Vec<&str> = v["distributions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut made_field = Field::pick("distributions", "Distributions", Source::Container(ContainerPick::Distributions))
        .multi()
        .value(made.join("\n"))
        .help("made by its pulls or linked to it, in any namespace; Pulp deletes them with it");
    if !made.is_empty() {
        made_field.shown = format!("{} selected", made.len());
    }
    [if required { remote.required() } else { remote }, made_field]
}

/// The request body of a distribution form without the binding: on edit only what changed (an emptied field null); on
/// create the filled fields and the flags that are on (off is Pulp's default).
fn dist_body(f: &Form, edit: bool) -> Result<Value, String> {
    let mut b = json!({});
    for fld in f.fields.iter().filter(|x| !edit || x.changed()) {
        let (k, v) = (fld.key.as_str(), f.get(&fld.key));
        match k {
            "mode" | "repository" | "number" => {}
            "labels" if edit || !v.is_empty() => b["pulp_labels"] = parse_labels(v)?,
            "distributions" => b[k] = v.split('\n').filter(|x| !x.is_empty()).collect::<Vec<_>>().into(),
            _ => put_plain(&mut b, fld, v, edit),
        }
    }
    Ok(b)
}

/// Put the text, flag or select field `fld` (value `v`) in the request body `b`.
fn put_plain(b: &mut Value, fld: &Field, v: &str, edit: bool) {
    let k = fld.key.as_str();
    if fld.kind == FieldKind::Bool {
        if edit || v == "true" {
            b[k] = (v == "true").into();
        }
    } else if v.is_empty() {
        if edit {
            b[k] = Value::Null;
        }
    } else {
        b[k] = if k == "base_path" { v.trim_matches('/') } else { v }.into();
    }
}

/// What the container distribution form binds; `None`: the binding stays (an edit without a repository that changes
/// neither Serve nor the number, or with an unchanged Serve = none). Pulp refuses one version of a push repository (HTTP
/// 400): refused here before any request, as is an edit that changes Serve or the number without a repository.
fn dist_bind(f: &Form, edit: bool) -> Result<Option<Bind>, String> {
    let (mode, repo) = (f.get("mode"), f.opt("repository").map(str::to_string));
    // A new distribution starts at the latest version, so Serve = none was chosen; an edit that starts at none and leaves
    // it keeps the binding.
    if mode == MODES[2] {
        return Ok(f.changed("mode").then_some(Bind::Nothing));
    }
    let Some(h) = repo else {
        return match edit {
            false => Err("Repository is required unless Serve = none".into()),
            // Without a repository nothing is bound: a changed Serve or number would send nothing.
            true if f.changed("mode") || f.changed("number") => Err("pick the repository to change what it serves".into()),
            true => Ok(None),
        };
    };
    if mode == MODES[0] {
        return Ok(Some(Bind::Latest(h)));
    }
    if RepoKind::from_href(&h) == Some(RepoKind::Push) {
        return Err("Pulp does not serve one version of a push repository: choose Serve = repository (latest)".into());
    }
    Ok(Some(Bind::Version(h, f.number("number"))))
}

/// Set the binding fields of `bind` in the request body `b`: one of `repository` and `repository_version`, the other
/// null.
async fn set_binding(c: &PulpClient, bind: &Bind, b: &mut Value) -> anyhow::Result<()> {
    let (repo, version) = match bind {
        Bind::Nothing => (Value::Null, Value::Null),
        Bind::Latest(h) => (h.as_str().into(), Value::Null),
        Bind::Version(h, Some(n)) => (Value::Null, format!("{h}versions/{n}/").into()),
        Bind::Version(h, None) => {
            let r: Value = c.get(h, &[("fields", "latest_version_href".into())]).await?;
            (Value::Null, r["latest_version_href"].clone())
        }
    };
    b["repository"] = repo;
    b["repository_version"] = version;
    Ok(())
}

/// Save the distribution form: at once, or after the typed name when the edit of `current` (href, name) changes what
/// pulls get (the binding, the base path or the private flag).
fn dist_save(app: &mut App, kind: DistKind, current: Option<(String, String)>, mut b: Value, bind: Option<Bind>, label: String) {
    app.job(label.clone(), move |ctx| async move {
        let c = &ctx.client;
        if let Some(bind) = &bind {
            set_binding(c, bind, &mut b).await?;
        }
        let confirm = match &current {
            Some((href, name)) if changes_pulls(&b, bind.is_some()) => {
                Some((name.clone(), dist_edit_lines(c, kind, href, &b, bind.is_some()).await?))
            }
            _ => None,
        };
        let go = move |app: &mut App| dist_submit(app, kind, current, b, label);
        ap(move |app| match confirm {
            Some((name, lines)) => app.confirm_danger(format!("Edit distribution {name}"), lines, &name.clone(), go),
            None => go(app),
        })
    });
}

/// Send the request body `b`: the patch of the distribution `current` (href, name), or the create of one.
fn dist_submit(app: &mut App, kind: DistKind, current: Option<(String, String)>, b: Value, label: String) {
    submit(app, label, move |c| async move {
        Ok(match current {
            Some((href, _)) => c.patch(&href, &b).await?,
            None => c.post(&c.api(kind.collection()), &b).await?,
        })
    })
}

/// Whether the request body `b` changes what pulls get: a binding (`bound`), the base path or the private flag.
fn changes_pulls(b: &Value, bound: bool) -> bool {
    bound || ["base_path", "private"].iter().any(|k| b.get(k).is_some())
}

/// What container distribution `d` (or the binding fields of a request body) serves.
fn serves(d: &Value) -> String {
    match (d["repository"].as_str(), d["repository_version"].as_str()) {
        (Some(r), _) => format!("the latest version of repository {}", short(r)),
        (_, Some(v)) => format!("one version, {}", short(v)),
        _ => "nothing".into(),
    }
}

/// The confirm lines of an edit of distribution `href` with the request body `b`: what it serves now and, when `bound`
/// (`b` has the binding), after; then the base path and private flag now and after (those that `b` changes).
async fn dist_edit_lines(c: &PulpClient, kind: DistKind, href: &str, b: &Value, bound: bool) -> anyhow::Result<Vec<String>> {
    let d: Value = c.get(href, &[]).await?;
    // A pull-through distribution has no registry path.
    let path = d["registry_path"].as_str().or(kind.marked_path(&d)).or(d["base_path"].as_str()).unwrap_or_default();
    let mut lines = vec![format!("Distribution {} ({path})", s(&d, "name"))];
    if kind == DistKind::Container {
        lines.push(format!("  now serves: {}", serves(&d)));
    }
    if bound {
        lines.push(format!("  will serve: {}", serves(b)));
    }
    lines.extend(url_change_lines(&d, b, &[]));
    if let Some(on) = b["private"].as_bool() {
        let yes = |on: bool| if on { "yes" } else { "no" };
        lines.push(format!("  private: {} -> {}", yes(d["private"] == true), yes(on)));
    }
    Ok(lines)
}

/// The confirm lines of a distribution delete: what Pulp deletes with it (read again: the list row may be old).
async fn dist_delete_lines(ctx: &Ctx, kind: DistKind, href: &str) -> anyhow::Result<Vec<String>> {
    let d: Value = ctx.client.get(href, &[]).await?;
    let name = s(&d, "name");
    Ok(match kind {
        DistKind::Container => {
            let gone = container::deleted_with(&ctx.client, &ctx.caps, &d).await?;
            let also = gone.map(|g| match g.kind {
                RepoKind::Push => format!("Pulp also deletes push repository {} with all its versions.", g.name),
                RepoKind::Sync => {
                    format!("Pulp also deletes repository {} with all its versions: no other distribution serves it.", g.name)
                }
            });
            [format!("Delete distribution {name}. Pulls of {} fail after the delete.", s(&d, "registry_path"))]
                .into_iter()
                .chain(also)
                .collect()
        }
        DistKind::PullThrough => {
            // The distributions in its list go with it (`on_delete=CASCADE`), not through the distribution delete, so
            // their repositories stay.
            let names = container::pull_through_impact(&ctx.client, &d).await?;
            let also = (!names.is_empty()).then(|| {
                let (n, names) = (names.len(), names.join(", "));
                format!("Pulp also deletes the {n} distribution(s) in its list (made by its pulls or linked to it): {names}; their repositories stay.")
            });
            [format!("Delete pull-through distribution {name}.")].into_iter().chain(also).collect()
        }
    })
}

/// An action on a container row of `Kind::Versions`.
/// A container version row: tags, compare, repair, delete. A container version is never a snapshot of a Content View,
/// so Delete has no Content View check.
pub fn version_action(app: &mut App, act: Act, item: Value) {
    let (href, number) = (s(&item, "pulp_href"), s(&item, "number"));
    let Some(kind) = RepoKind::from_href(&href) else { return };
    match act {
        Act::Content => open_tags(app, href),
        Act::Compare => version_compare(app, container::CONTENT_TYPES, |o| RepoKind::from_href(o).is_some(), href),
        Act::Repair => repair(app, kind.version_repair(), href, number),
        Act::Delete => app.job(format!("impact of deleting version {number}"), move |ctx| async move {
            let by = container::version_protection(&ctx.client, &href).await?;
            version_delete_dialog(number, href, None, by)
        }),
        _ => {}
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

    /// The Repair and Delete keys start the repair form and the delete impact on a sync repository version, and do
    /// nothing on a push repository version (Pulp allows only list and retrieve there).
    #[tokio::test]
    async fn repair_and_delete_keys_run_on_a_sync_version_and_not_on_a_push_version() {
        use crate::tui::app::ListState;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        for (repo, runs) in [("container", true), ("container-push", false)] {
            let href = format!("{API}repositories/container/{repo}/1/");
            let kind = Kind::Versions(Some((href.clone(), "ns/web".into())));
            (app.screen, app.list) = (Screen::List(kind.clone()), ListState::new(kind));
            app.list.items = vec![json!({ "pulp_href": format!("{href}versions/2/"), "number": 2 })];
            for act in [Act::Repair, Act::Delete] {
                (app.modal, app.jobs) = (None, vec![]);
                app.handle_key(KeyEvent::new(KeyCode::Char(act.key()), KeyModifiers::NONE));
                assert_eq!(app.modal.is_some() || !app.jobs.is_empty(), runs, "{repo} {act:?}");
            }
        }
    }

    use crate::pulp::Capabilities;
    use crate::pulp::container::{RemoteKind, RepoKind};
    use crate::tui::actions::tests::{answer, bodies, fill_and_submit, get, page, set, settle};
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
        assert_eq!(
            acts(RepoKind::Push),
            [Act::Versions, Act::Content, Act::Sign, Act::RemoveSignatures, Act::Edit, Act::ObjectRoles, Act::Inspect]
        );
        assert_eq!(
            acts(RepoKind::Sync),
            [
                Act::Versions,
                Act::Content,
                Act::Sync,
                Act::SyncHistory,
                Act::CopyContent,
                Act::Sign,
                Act::Create,
                Act::Edit,
                Act::Delete,
                Act::ObjectRoles,
                Act::Inspect
            ]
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

    use super::dist_form;
    use crate::pulp::container::DistKind;
    use crate::tui::kinds::s;

    fn dists(k: DistKind) -> Kind {
        Kind::Container(ContainerScreen::Distributions(k))
    }

    const SYNC: &str = "/pulp/api/v3/repositories/container/container/0190abcd-1234/";
    const PUSH: &str = "/pulp/api/v3/repositories/container/container-push/0190cdef-5678/";

    /// A container distribution `n` named `name` at base path `path` with the binding `bind`.
    fn ctr_dist(n: u32, name: &str, path: &str, bind: serde_json::Value) -> serde_json::Value {
        let mut d = json!({ "pulp_href": format!("{API}distributions/container/container/{n}/"), "name": name, "base_path": path,
            "registry_path": format!("127.0.0.1:8080/{path}"), "repository": null, "repository_version": null,
            "private": false, "hidden": false, "description": null, "pulp_labels": {} });
        d.as_object_mut().unwrap().extend(bind.as_object().unwrap().clone());
        d
    }

    #[tokio::test]
    async fn container_distribution_delete_names_what_pulp_deletes_with_it() {
        use wiremock::matchers::{method, path, query_param};
        let server = wiremock::MockServer::start().await;
        get(&server, SYNC, json!({ "name": "ns/web" })).await;
        get(&server, PUSH, json!({ "name": "ns/p" })).await;
        let serving = wiremock::ResponseTemplate::new(200).set_body_json(page(json!([{}])));
        wiremock::Mock::given(method("GET"))
            .and(path(format!("{API}distributions/container/container/")))
            .and(query_param("repository", SYNC))
            .respond_with(serving)
            .mount(&server)
            .await;
        let pulls = |p: &str| format!("Delete distribution {p}. Pulls of 127.0.0.1:8080/{p} fail after the delete.");
        for (d, also) in [
            (
                ctr_dist(1, "ns/web", "ns/web", json!({ "repository": SYNC })),
                vec!["Pulp also deletes repository ns/web with all its versions: no other distribution serves it."],
            ),
            (
                ctr_dist(2, "ns/p", "ns/p", json!({ "repository": PUSH })),
                vec!["Pulp also deletes push repository ns/p with all its versions."],
            ),
            (ctr_dist(3, "ns/v1", "ns/v1", json!({ "repository_version": format!("{SYNC}versions/1/") })), vec![]),
        ] {
            let (href, name) = (s(&d, "pulp_href"), s(&d, "name"));
            get(&server, &href, d.clone()).await;
            answer(&server, "DELETE", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
            let (mut app, mut rx) = connected(&server).await;
            app.list.kind = dists(DistKind::Container);
            // The list row may be old: the confirm reads the distribution again.
            actions::run(&mut app, Act::Delete, json!({ "pulp_href": href, "name": name }));
            settle(&mut app, &mut rx).await;
            let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm: {name}") };
            assert_eq!(lines, [vec![pulls(&name).as_str()], also].concat(), "{name}");
            assert_eq!(typed.as_deref(), Some(name.as_str()));
            assert!(bodies(&server, "DELETE", &href).await.is_empty(), "nothing is deleted before the typed name");
            on_yes.unwrap()(&mut app);
            settle(&mut app, &mut rx).await;
            assert_eq!(bodies(&server, "DELETE", &href).await.len(), 1);
            let repos = bodies(&server, "DELETE", SYNC).await.len() + bodies(&server, "DELETE", PUSH).await.len();
            assert_eq!(repos, 0, "only the distribution: Pulp deletes the repository with it");
        }
    }

    /// Its list holds the distributions of its pulls and the ones that a user linked to it, in any namespace: Pulp
    /// deletes them all with it (`on_delete=CASCADE`). The confirm names each, from one read of the container
    /// distributions; one that the user cannot see by its id.
    #[tokio::test]
    async fn pull_through_distribution_delete_names_the_distributions_in_its_list() {
        let server = wiremock::MockServer::start().await;
        let href = format!("{API}distributions/container/pull-through/1/");
        let d = |n: u32| format!("{API}distributions/container/container/{n}/");
        get(&server, &href, json!({ "pulp_href": href, "name": "hub", "base_path": "hub", "distributions": [d(1), d(2), d(9)] })).await;
        let rows =
            json!([{ "pulp_href": d(1), "name": "hub/a" }, { "pulp_href": d(2), "name": "other/b" }, { "pulp_href": d(3), "name": "x" }]);
        get(&server, &format!("{API}distributions/container/container/"), page(rows)).await;
        answer(&server, "DELETE", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::PullThrough);
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": href, "name": "hub", "distributions": [] }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm") };
        let also = "Pulp also deletes the 3 distribution(s) in its list (made by its pulls or linked to it): hub/a, other/b, 9; their repositories stay.";
        assert_eq!(lines, ["Delete pull-through distribution hub.", also]);
        assert_eq!(typed.as_deref(), Some("hub"));
        on_yes.unwrap()(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "DELETE", &href).await.len(), 1);
    }

    #[tokio::test]
    async fn one_version_of_a_push_repository_is_refused_in_the_form() {
        use crate::tui::actions::tests::set;
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        app.list.kind = dists(DistKind::Container);
        actions::run(&mut app, Act::Create, json!(null));
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        for (k, v) in [("name", "p"), ("base_path", "ns/p"), ("mode", "one version"), ("repository", PUSH)] {
            set(&mut form, k, v);
        }
        assert_eq!(
            submit(&mut app, &form).unwrap_err(),
            "Pulp does not serve one version of a push repository: choose Serve = repository (latest)"
        );
        assert!(app.jobs.is_empty(), "refused before any request");
    }

    /// The Repository field is empty on edit (empty keeps the binding): a changed Serve or Version number without it
    /// would send nothing and say "done" while clients still pull the old content.
    #[tokio::test]
    async fn a_serve_change_on_edit_needs_the_repository() {
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        app.list.kind = dists(DistKind::Container);
        let latest = ctr_dist(1, "web", "ns/web", json!({ "repository": SYNC }));
        let nothing = ctr_dist(2, "idle", "ns/idle", json!({}));
        for (d, change) in [
            (&latest, vec![("mode", "one version"), ("number", "3")]),
            (&latest, vec![("number", "3")]),
            (&nothing, vec![("mode", "repository (latest)")]),
        ] {
            actions::run(&mut app, Act::Edit, d.clone());
            let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
            change.iter().for_each(|(k, v)| set(&mut form, k, v));
            assert_eq!(submit(&mut app, &form), Err("pick the repository to change what it serves".to_string()), "{change:?}");
            assert!(app.jobs.is_empty(), "refused before any request: {change:?}");
        }
    }

    #[tokio::test]
    async fn container_distribution_create_sends_the_binding() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}distributions/container/container/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        get(&server, SYNC, json!({ "latest_version_href": format!("{SYNC}versions/5/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::Container);
        let v = |n: u32| format!("{SYNC}versions/{n}/");
        // The flag of each case is set in the form too.
        for (mode, number, flag, binding) in [
            ("repository (latest)", "", "private", json!({ "repository": SYNC, "repository_version": null, "private": true })),
            ("one version", "3", "hidden", json!({ "repository": null, "repository_version": v(3), "hidden": true })),
            ("one version", "", "", json!({ "repository": null, "repository_version": v(5) })),
            ("none", "", "", json!({ "repository": null, "repository_version": null })),
        ] {
            actions::run(&mut app, Act::Create, json!(null));
            let mut values = vec![("name", "web"), ("base_path", "/ns/web/"), ("mode", mode), ("repository", SYNC), ("number", number)];
            values.extend((!flag.is_empty()).then_some((flag, "true")));
            fill_and_submit(&mut app, &values);
            settle(&mut app, &mut rx).await;
            let mut want = json!({ "name": "web", "base_path": "ns/web" });
            want.as_object_mut().unwrap().extend(binding.as_object().unwrap().clone());
            assert_eq!(bodies(&server, "POST", &c).await.pop(), Some(want), "{mode} {number}");
        }
    }

    #[tokio::test]
    async fn a_container_base_path_edit_needs_the_typed_name() {
        let server = wiremock::MockServer::start().await;
        let d = ctr_dist(1, "web", "ns/web", json!({ "repository": SYNC }));
        let href = s(&d, "pulp_href");
        get(&server, &href, d.clone()).await;
        answer(&server, "PATCH", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::Container);
        let head = ["Distribution web (127.0.0.1:8080/ns/web)", "  now serves: the latest version of repository 0190abcd-1234"];
        for (change, more, body) in [
            (
                vec![("base_path", "ns/www")],
                vec!["  base path:   ns/web -> ns/www", "Clients of the old URL get HTTP 404 after the change."],
                json!({ "base_path": "ns/www" }),
            ),
            (vec![("private", "true")], vec!["  private: no -> yes"], json!({ "private": true })),
            (vec![("mode", "none")], vec!["  will serve: nothing"], json!({ "repository": null, "repository_version": null })),
        ] {
            actions::run(&mut app, Act::Edit, d.clone());
            fill_and_submit(&mut app, &change);
            settle(&mut app, &mut rx).await;
            let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm: {change:?}") };
            assert_eq!(typed.as_deref(), Some("web"));
            assert_eq!(lines, [head.to_vec(), more].concat(), "{change:?}");
            let sent = bodies(&server, "PATCH", &href).await.len();
            on_yes.unwrap()(&mut app);
            settle(&mut app, &mut rx).await;
            assert_eq!(bodies(&server, "PATCH", &href).await[sent..], [body], "{change:?}");
        }
        actions::run(&mut app, Act::Edit, d);
        fill_and_submit(&mut app, &[("labels", "team=ops"), ("hidden", "true")]);
        settle(&mut app, &mut rx).await;
        assert!(app.modal.is_none(), "labels and hidden change no pull");
        assert_eq!(bodies(&server, "PATCH", &href).await.last(), Some(&json!({ "hidden": true, "pulp_labels": { "team": "ops" } })));
    }

    /// pulp_container refuses every `content_guard` value on these distributions (its field names a route that does not
    /// exist; 2.22.8, 2.27.0, 2.30.1) and sets its own content-redirect guard on each save: the forms have no guard
    /// field, say why, and no create or edit sends one.
    #[tokio::test]
    async fn distribution_forms_have_no_content_guard_and_send_none() {
        let server = wiremock::MockServer::start().await;
        let guard = format!("{API}contentguards/core/content_redirect/1/");
        let note = "Content guard: Pulp sets its own content-redirect guard on this distribution and resets it on every edit; its API refuses another guard (a route mismatch in pulp_container).";
        let (mut app, mut rx) = connected(&server).await;
        for (kind, fill) in [
            (DistKind::Container, vec![("name", "web"), ("base_path", "ns/web"), ("mode", "none")]),
            (DistKind::PullThrough, vec![("name", "hub"), ("base_path", "hub"), ("remote", "/r/1/")]),
        ] {
            let c = format!("{API}{}", kind.collection());
            let href = format!("{c}1/");
            answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
            answer(&server, "PATCH", &href, 202, json!({ "task": format!("{API}tasks/2/") })).await;
            app.list.kind = dists(kind);
            let row = json!({ "pulp_href": href, "name": "d", "base_path": "ns/d", "content_guard": guard, "remote": "/r/1/",
                "distributions": [], "pulp_labels": {} });
            for (act, item, values) in [(Act::Create, json!(null), fill), (Act::Edit, row, vec![("description", "x")])] {
                actions::run(&mut app, act, item);
                let Some(Modal::Form { form, .. }) = &app.modal else { panic!("no form: {kind:?} {act:?}") };
                assert!(form.fields.iter().all(|f| f.key != "content_guard"), "{kind:?} {act:?}");
                assert!(form.notes.contains(&note.to_string()), "{kind:?} {act:?}: {:?}", form.notes);
                fill_and_submit(&mut app, &values);
                settle(&mut app, &mut rx).await;
            }
            let sent = [bodies(&server, "POST", &c).await, bodies(&server, "PATCH", &href).await].concat();
            assert_eq!(sent.len(), 2, "{kind:?}: {sent:?}");
            assert!(sent.iter().all(|b| b.get("content_guard").is_none()), "{kind:?}: {sent:?}");
        }
    }

    #[test]
    fn distribution_forms_follow_the_kind_and_the_schema() {
        use super::dist_form;
        let keys = |k, caps: Option<&Capabilities>, item: Option<&serde_json::Value>| {
            dist_form(k, caps, item).fields.into_iter().map(|f| (f.key, f.required)).collect::<Vec<_>>()
        };
        let common = ["private", "hidden", "description", "labels"].map(|k| (k.to_string(), false));
        let head = |more: &[(&str, bool)]| {
            let mut v = vec![("name".to_string(), true), ("base_path".to_string(), true)];
            v.extend(more.iter().map(|(k, r)| (k.to_string(), *r)));
            v.extend(common.clone());
            v
        };
        assert_eq!(keys(DistKind::Container, None, None), head(&[("mode", false), ("repository", false), ("number", false)]));
        assert_eq!(keys(DistKind::PullThrough, None, None), head(&[("remote", true), ("distributions", false)]));
        let hub = json!({ "name": "hub", "remote": "/r/1/", "distributions": ["/d/1/", "/d/2/"] });
        assert_eq!(keys(DistKind::PullThrough, None, Some(&hub))[2], ("remote".to_string(), false), "required on create only");
        let mut caps = Capabilities::default();
        caps.schemas.insert("container.ContainerDistribution".into(), ["name", "base_path"].map(String::from).into());
        let kept: Vec<String> = keys(DistKind::Container, Some(&caps), None).into_iter().map(|(k, _)| k).collect();
        assert_eq!(kept, ["name", "base_path", "mode", "repository", "number", "labels"]);
        let form = dist_form(DistKind::PullThrough, None, Some(&hub));
        assert_eq!(form.get("distributions"), "/d/1/\n/d/2/");
    }

    #[test]
    fn a_distribution_form_shows_what_the_distribution_serves_and_made() {
        let latest = json!({ "name": "web", "repository": SYNC, "repository_version": null });
        let pinned = json!({ "name": "web", "repository": null, "repository_version": format!("{SYNC}versions/2/") });
        let nothing = json!({ "name": "web", "repository": null, "repository_version": null });
        let serve = |item: Option<&serde_json::Value>| dist_form(DistKind::Container, None, item).get("mode").to_string();
        assert_eq!(serve(Some(&latest)), "repository (latest)");
        assert_eq!(serve(Some(&pinned)), "one version");
        assert_eq!(serve(Some(&nothing)), "none");
        assert_eq!(serve(None), "repository (latest)", "a new distribution serves the latest version");
        let shown = |hub: serde_json::Value| {
            let form = dist_form(DistKind::PullThrough, None, Some(&hub));
            form.fields.iter().find(|f| f.key == "distributions").map(|f| f.shown.clone()).unwrap()
        };
        assert_eq!(shown(json!({ "name": "hub", "distributions": ["/d/1/", "/d/2/"] })), "2 selected");
        assert_eq!(shown(json!({ "name": "hub", "distributions": [] })), "");
    }

    #[tokio::test]
    async fn distribution_labels_are_sent_on_create_and_cleared_on_edit() {
        let server = wiremock::MockServer::start().await;
        let (c, d) =
            (format!("{API}distributions/container/container/"), ctr_dist(1, "web", "ns/web", json!({ "pulp_labels": { "a": "b" } })));
        let href = s(&d, "pulp_href");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        answer(&server, "PATCH", &href, 202, json!({ "task": format!("{API}tasks/2/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::Container);
        actions::run(&mut app, Act::Create, json!(null));
        fill_and_submit(&mut app, &[("name", "web"), ("base_path", "ns/web"), ("mode", "none"), ("labels", "a=b")]);
        settle(&mut app, &mut rx).await;
        let want =
            json!({ "name": "web", "base_path": "ns/web", "repository": null, "repository_version": null, "pulp_labels": { "a": "b" } });
        assert_eq!(bodies(&server, "POST", &c).await, [want]);
        actions::run(&mut app, Act::Edit, d);
        fill_and_submit(&mut app, &[("labels", "")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "PATCH", &href).await, [json!({ "pulp_labels": {} })]);
    }

    /// An empty list leaves the line out; a row without the field fails the read (as the namespace delete does): a count
    /// of 0 would let the confirm name less than Pulp deletes.
    #[tokio::test]
    async fn pull_through_distribution_delete_of_an_empty_list_or_a_row_without_the_list() {
        let href = format!("{API}distributions/container/pull-through/1/");
        for (hub, confirm) in
            [(json!({ "pulp_href": href, "name": "hub", "distributions": [] }), true), (json!({ "pulp_href": href, "name": "hub" }), false)]
        {
            let server = wiremock::MockServer::start().await;
            get(&server, &href, hub.clone()).await;
            let (mut app, mut rx) = connected(&server).await;
            app.list.kind = dists(DistKind::PullThrough);
            actions::run(&mut app, Act::Delete, json!({ "pulp_href": href, "name": "hub" }));
            settle(&mut app, &mut rx).await;
            match app.modal.take() {
                Some(Modal::Confirm { lines, .. }) if confirm => assert_eq!(lines, ["Delete pull-through distribution hub."]),
                m => {
                    assert!(!confirm && !matches!(m, Some(Modal::Confirm { .. })), "{hub}");
                    let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
                    assert!(notices.iter().any(|n| n.contains("hub has no distributions field")), "{notices:?}");
                }
            }
        }
    }

    /// pulp_container 2.30 keeps the base path of a pull-through distribution in the label `pulp_container.pull_through`
    /// and finds the distribution of a pull by it; it refuses a base path change, but takes labels without the marker.
    #[tokio::test]
    async fn a_marked_pull_through_edit_keeps_the_marker_and_has_no_base_path_field() {
        let server = wiremock::MockServer::start().await;
        let href = format!("{API}distributions/container/pull-through/1/");
        let hub = json!({ "pulp_href": href, "name": "hub", "base_path": "6f1c-uuid", "remote": "/r/1/", "distributions": [],
            "pulp_labels": { "pulp_container.pull_through": "hub" } });
        answer(&server, "PATCH", &href, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::PullThrough);
        let keep = "keep the label pulp_container.pull_through=hub: Pulp finds this distribution by it; without it, pulls through hub stop";
        for (labels, refused) in
            [("", true), ("pulp_container.pull_through=other", true), ("pulp_container.pull_through=hub,team=ops", false)]
        {
            actions::run(&mut app, Act::Edit, hub.clone());
            let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
            assert!(form.fields.iter().all(|f| f.key != "base_path"), "Pulp refuses a base path change");
            assert!(
                form.notes.contains(
                    &"Base path: hub. Pulp keeps it in the label pulp_container.pull_through and does not let it change.".to_string()
                ),
                "{:?}",
                form.notes
            );
            set(&mut form, "labels", labels);
            let r = submit(&mut app, &form);
            assert_eq!(r.as_ref().err().map(String::as_str), refused.then_some(keep), "{labels}");
            settle(&mut app, &mut rx).await;
        }
        let want = json!({ "pulp_labels": { "pulp_container.pull_through": "hub", "team": "ops" } });
        assert_eq!(bodies(&server, "PATCH", &href).await, [want], "only the edit that keeps the marker is sent");
        get(&server, &href, hub.clone()).await;
        actions::run(&mut app, Act::Edit, hub);
        fill_and_submit(&mut app, &[("private", "true")]);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines[0], "Distribution hub (hub)", "the base path of the label, not the UUID");
    }

    #[tokio::test]
    async fn pull_through_distribution_create_sends_the_remote_and_its_distributions() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}distributions/container/pull-through/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = dists(DistKind::PullThrough);
        actions::run(&mut app, Act::Create, json!(null));
        fill_and_submit(&mut app, &[("name", "hub"), ("base_path", "hub"), ("remote", "/r/1/"), ("distributions", "/d/1/\n/d/2/")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(
            bodies(&server, "POST", &c).await,
            [json!({ "name": "hub", "base_path": "hub", "remote": "/r/1/", "distributions": ["/d/1/", "/d/2/"] })]
        );
    }

    fn namespaces() -> Kind {
        Kind::Container(ContainerScreen::Namespaces)
    }

    const NS: &str = "/pulp/api/v3/pulp_container/namespaces/1/";

    /// Serve the distribution lists and the repositories that the namespace delete reads (`NS` holds `a`, `b` and the
    /// pull-through `hub`; `c` is in another namespace).
    async fn serve_namespace(server: &wiremock::MockServer) {
        use wiremock::matchers::{method, path, query_param};
        get(server, SYNC, json!({ "name": "ns/web" })).await;
        get(server, PUSH, json!({ "name": "ns/p" })).await;
        let serving = wiremock::ResponseTemplate::new(200).set_body_json(page(json!([{}])));
        wiremock::Mock::given(method("GET"))
            .and(path(format!("{API}distributions/container/container/")))
            .and(query_param("repository", SYNC))
            .respond_with(serving)
            .mount(server)
            .await;
        let other = "/pulp/api/v3/pulp_container/namespaces/2/";
        let d = |n: u32, name: &str, ns: &str, repo: &str| ctr_dist(n, name, name, json!({ "namespace": ns, "repository": repo }));
        let all = page(json!([d(1, "ns/a", NS, PUSH), d(2, "ns/b", NS, SYNC), d(3, "other/c", other, "")]));
        get(server, &format!("{API}distributions/container/container/"), all).await;
        // `other/c` is listed by `ns-hub`: it goes with the hub, but its repository stays. So does `7`, which the user
        // cannot see (not in the list above).
        let (linked, hidden) = (format!("{API}distributions/container/container/3/"), format!("{API}distributions/container/container/7/"));
        let hubs = page(json!([
            { "name": "ns-hub", "namespace": NS, "distributions": [linked, hidden] },
            { "name": "other-hub", "namespace": other, "distributions": [] },
        ]));
        get(server, &format!("{API}distributions/container/pull-through/"), hubs).await;
    }

    #[tokio::test]
    async fn namespace_delete_needs_the_typed_name() {
        let server = wiremock::MockServer::start().await;
        serve_namespace(&server).await;
        answer(&server, "DELETE", NS, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = namespaces();
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": NS, "name": "ns" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Delete namespace ns and everything in it:",
                "  2 distribution(s): ns/a, ns/b",
                "  1 pull-through distribution(s): ns-hub",
                "  2 distribution(s) in other namespaces or hidden from you, linked to its pull-through distributions: other/c, 7",
                "  2 repository(ies) that go with their distribution: ns/p (push), ns/web",
                "Pulp cannot undo this."
            ]
        );
        assert_eq!(typed.as_deref(), Some("ns"));
        assert!(bodies(&server, "DELETE", NS).await.is_empty(), "nothing is deleted before the typed name");
        on_yes.unwrap()(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "DELETE", NS).await.len(), 1);
        let others = server.received_requests().await.unwrap().iter().filter(|r| r.method.as_str() == "DELETE").count();
        assert_eq!(others, 1, "only the namespace: Pulp deletes what the lines name with it");
    }

    #[tokio::test]
    async fn an_empty_namespace_delete_leaves_out_the_lines_with_zero() {
        let server = wiremock::MockServer::start().await;
        get(&server, &format!("{API}distributions/container/container/"), page(json!([]))).await;
        get(&server, &format!("{API}distributions/container/pull-through/"), page(json!([]))).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = namespaces();
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": NS, "name": "ns" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines, ["Delete namespace ns and everything in it:", "Pulp cannot undo this."]);
    }

    #[tokio::test]
    async fn a_failed_impact_read_ends_the_namespace_delete_without_a_confirm() {
        let server = wiremock::MockServer::start().await;
        serve_namespace(&server).await;
        // The repository of `ns/a` cannot be read.
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path(PUSH))
            .respond_with(wiremock::ResponseTemplate::new(500))
            .with_priority(1)
            .mount(&server)
            .await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = namespaces();
        actions::run(&mut app, Act::Delete, json!({ "pulp_href": NS, "name": "ns" }));
        settle(&mut app, &mut rx).await;
        assert!(!matches!(app.modal, Some(Modal::Confirm { .. })), "no confirm after a failed read");
        let sent = server.received_requests().await.unwrap();
        assert!(sent.iter().all(|r| r.method.as_str() != "DELETE"), "no DELETE");
    }

    #[tokio::test]
    async fn namespace_create_sends_the_name_and_labels() {
        let server = wiremock::MockServer::start().await;
        let c = format!("{API}pulp_container/namespaces/");
        answer(&server, "POST", &c, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = namespaces();
        actions::run(&mut app, Act::Create, json!(null));
        fill_and_submit(&mut app, &[("name", "team"), ("labels", "a=b")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &c).await, [json!({ "name": "team", "pulp_labels": { "a": "b" } })]);
        actions::run(&mut app, Act::Create, json!(null));
        fill_and_submit(&mut app, &[("name", "ops")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &c).await[1..], [json!({ "name": "ops", "pulp_labels": {} })], "a create sends every field");
    }

    #[test]
    fn namespaces_have_no_edit() {
        assert_eq!(ContainerScreen::Namespaces.actions(), [Act::Create, Act::Delete, Act::ObjectRoles, Act::Inspect]);
        assert!(!ContainerScreen::Namespaces.actions().contains(&Act::Edit), "Pulp has no PATCH for a namespace");
    }

    fn version(n: u32) -> String {
        format!("{API}repositories/container/container/1/versions/{n}/")
    }

    #[tokio::test]
    async fn container_version_delete_names_the_distribution_that_follows_its_latest_version() {
        let server = wiremock::MockServer::start().await;
        let repo = format!("{API}repositories/container/container/1/");
        get(&server, &repo, json!({ "latest_version_href": version(2) })).await;
        let web = json!({ "pulp_href": "/d/1/", "name": "web", "base_path": "ns/web", "repository": repo });
        get(&server, &format!("{API}distributions/container/container/"), page(json!([web]))).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = Kind::Versions(None);
        let delete =
            |app: &mut crate::tui::app::App, n: u32| actions::run(app, Act::Delete, json!({ "pulp_href": version(n), "number": n }));

        delete(&mut app, 2);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Text { title, lines, .. }) = app.modal.take() else { panic!("no refusal") };
        assert_eq!(title, "Cannot delete version 2");
        assert!(lines.contains(&"  web (ns/web): follows the repository; this is its latest version".to_string()), "{lines:?}");

        delete(&mut app, 1);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, .. }) = app.modal.take() else { panic!("no confirm") };
        let id = crate::tui::kinds::short(&version(1));
        assert_eq!(lines[0], format!("Delete repository version 1 ({id})."));
        assert_eq!(typed.as_deref(), Some(id.as_str()));
    }

    #[tokio::test]
    async fn container_compare_lists_the_tags_that_differ() {
        use wiremock::matchers::{method, path, query_param};
        let server = wiremock::MockServer::start().await;
        let tags = |names: &[&str]| page(names.iter().map(|n| json!({ "pulp_href": format!("/t/{n}/"), "name": n })).collect());
        for (n, names) in [(1, &["1"][..]), (2, &["1", "2"][..])] {
            get(&server, &version(n), json!({ "pulp_href": version(n), "number": n, "content_summary": { "present": {} } })).await;
            wiremock::Mock::given(method("GET"))
                .and(path(format!("{API}content/container/tags/")))
                .and(query_param("repository_version", version(n)))
                .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(tags(names)))
                .mount(&server)
                .await;
        }
        for other in ["manifests", "blobs", "signatures"] {
            get(&server, &format!("{API}content/container/{other}/"), page(json!([]))).await;
        }
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = Kind::Versions(None);
        app.list.marked = [version(1)].into();
        actions::run(&mut app, Act::Compare, json!({ "pulp_href": version(2), "number": 2 }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Text { lines, .. }) = app.modal.take() else { panic!("no comparison") };
        assert!(lines.contains(&"+ tag 2".to_string()), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("tag 1")), "{lines:?}");
    }

    #[tokio::test]
    async fn container_repair_needs_the_container_repair_endpoint() {
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        let mut caps = Capabilities::default();
        caps.paths.insert("repositories/".into());
        app.conn.as_mut().unwrap().caps = caps.into();
        app.list.kind = Kind::Versions(None);
        actions::run(&mut app, Act::Repair, json!({ "pulp_href": version(1), "number": 1 }));
        assert!(app.modal.is_none());
        let last = app.notices.back().map(|n| n.text.clone());
        assert_eq!(
            last.as_deref(),
            Some("not supported by this server: repository version repair ({container_container_repository_version_href}repair/)")
        );
    }

    #[test]
    fn the_namespace_form_follows_the_schema() {
        use super::namespace_form;
        let keys = |caps: Option<&Capabilities>| namespace_form(caps).fields.into_iter().map(|f| (f.key, f.required)).collect::<Vec<_>>();
        assert_eq!(keys(None), [("name".to_string(), true), ("labels".to_string(), false)]);
        let mut caps = Capabilities::default();
        caps.schemas.insert("container.ContainerNamespace".into(), ["name"].map(String::from).into());
        assert_eq!(keys(Some(&caps)), [("name".to_string(), true)], "a server without pulp_labels has no labels field");
    }

    /// The sync form of the repository `row`, open in a screen of sync repositories.
    async fn sync_form(server: &wiremock::MockServer, row: serde_json::Value) -> (crate::tui::app::App, Rx) {
        let (mut app, rx) = connected(server).await;
        app.list.kind = repos(RepoKind::Sync);
        actions::run(&mut app, Act::Sync, row);
        (app, rx)
    }

    type Rx = tokio::sync::mpsc::UnboundedReceiver<crate::tui::app::Msg>;

    #[tokio::test]
    async fn mirror_sync_of_a_retain_1_container_repository_needs_the_typed_name() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        let (remote, sync) = (format!("{API}remotes/container/container/1/"), format!("{r}sync/"));
        let row = json!({ "pulp_href": r, "name": "web", "remote": remote, "retain_repo_versions": 1, "latest_version_href": format!("{r}versions/3/") });
        get(&server, &r, row.clone()).await;
        get(&server, &format!("{API}distributions/container/container/"), page(json!([]))).await;
        answer(&server, "POST", &sync, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = sync_form(&server, row).await;
        fill_and_submit(&mut app, &[("policy", "mirror"), ("signed_only", "true")]);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(typed.as_deref(), Some("web"));
        let warn = "WARNING: retain_repo_versions = 1 and no distribution serves the current version of web: Pulp deletes it after the new version.";
        assert!(lines.iter().any(|l| l == warn), "{lines:?}");
        assert!(bodies(&server, "POST", &sync).await.is_empty(), "nothing is sent before a yes");
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(
            bodies(&server, "POST", &sync).await,
            [json!({ "mirror": true, "signed_only": true })],
            "the default remote is not sent"
        );
    }

    #[tokio::test]
    async fn additive_container_sync_sends_the_picked_remote_without_a_confirm() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        let sync = format!("{r}sync/");
        answer(&server, "POST", &sync, 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, mut rx) = sync_form(&server, json!({ "pulp_href": r, "name": "web" })).await;
        fill_and_submit(&mut app, &[("remote", "/r/9/")]);
        settle(&mut app, &mut rx).await;
        assert!(!matches!(app.modal, Some(Modal::Confirm { .. })));
        assert_eq!(bodies(&server, "POST", &sync).await, [json!({ "remote": "/r/9/", "mirror": false })]);
    }

    #[tokio::test]
    async fn container_sync_without_any_remote_is_refused_in_the_form() {
        let server = wiremock::MockServer::start().await;
        let r = format!("{API}repositories/container/container/1/");
        let (mut app, _rx) = sync_form(&server, json!({ "pulp_href": r, "name": "web", "remote": null })).await;
        let Some(Modal::Form { form, mut submit }) = app.modal.take() else { panic!("no form") };
        assert_eq!(
            submit(&mut app, &form),
            Err("web has no default remote: pick a remote, or set the default remote with Edit".to_string())
        );
    }

    const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// An app on the Content screen `kind` of version `shown` of the repository `repo` (name `name`, latest version
    /// `latest`); the server answers the repository read and the POST `action` with a task that made `made`.
    async fn on_content(
        repo: &str,
        name: &str,
        (shown, latest, made): (u32, u32, u32),
        kind: ContentKind,
        action: &str,
    ) -> (wiremock::MockServer, crate::tui::app::App, Rx) {
        use crate::tui::app::{ListState, Screen};
        let server = wiremock::MockServer::start().await;
        let v = |n: u32| format!("{repo}versions/{n}/");
        get(&server, repo, json!({ "pulp_href": repo, "name": name, "latest_version_href": v(latest) })).await;
        answer(&server, "POST", &format!("{repo}{action}"), 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let done = json!({ "pulp_href": format!("{API}tasks/1/"), "state": "completed", "created_resources": [v(made)] });
        get(&server, &format!("{API}tasks/1/"), done).await;
        let (mut app, rx) = connected(&server).await;
        let k = Kind::Container(ContainerScreen::Content { version: v(shown), kind });
        (app.screen, app.list) = (Screen::List(k.clone()), ListState::new(k));
        (server, app, rx)
    }

    #[tokio::test]
    async fn untag_from_an_older_version_says_it_changes_the_latest() {
        use crate::tui::app::Screen;
        let repo = format!("{API}repositories/container/container/1/");
        let (server, mut app, mut rx) = on_content(&repo, "ns/web", (3, 5, 6), ContentKind::Tag, "untag/").await;
        actions::run(&mut app, Act::Untag, json!({ "pulp_href": "/t/1/", "name": "1" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Remove tag 1 from ns/web in a new version; the manifest stays.",
                "NOTE: this changes the LATEST version 5 of ns/web, not the version 3 shown here."
            ]
        );
        assert_eq!(typed, None);
        assert!(bodies(&server, "POST", &format!("{repo}untag/")).await.is_empty(), "nothing is sent before a yes");
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}untag/")).await, [json!({ "tag": "1" })]);
        let v6 = format!("{repo}versions/6/");
        assert_eq!(app.screen, Screen::List(Kind::Container(ContainerScreen::Content { version: v6, kind: ContentKind::Tag })));
        let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
        assert!(notices.contains(&"removed tag 1: now showing version 6".to_string()), "{notices:?}");
    }

    #[tokio::test]
    async fn tag_sends_the_name_and_the_digest_and_names_no_note_on_the_latest_version() {
        let repo = format!("{API}repositories/container/container/1/");
        let (server, mut app, mut rx) = on_content(&repo, "ns/web", (5, 5, 6), ContentKind::Manifest, "tag/").await;
        actions::run(&mut app, Act::Tag, json!({ "pulp_href": "/m/1/", "digest": DIGEST }));
        fill_and_submit(&mut app, &[("tag", "v2")]);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines, ["Tag manifest sha256:0123456789ab as v2 in a new version of ns/web."]);
        assert_eq!(typed, None);
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}tag/")).await, [json!({ "tag": "v2", "digest": DIGEST })]);
    }

    /// With retain_repo_versions = 1 and no distribution on the current version, the new version makes Pulp delete the
    /// current one: the confirm of an untag or a tag names that and needs the typed repository name.
    #[tokio::test]
    async fn a_new_version_that_deletes_the_current_one_needs_the_typed_repository_name() {
        use crate::tui::app::{ListState, Screen};
        let server = wiremock::MockServer::start().await;
        let repo = format!("{API}repositories/container/container/1/");
        let v = |n: u32| format!("{repo}versions/{n}/");
        let r = json!({ "pulp_href": repo, "name": "ns/web", "latest_version_href": v(2), "retain_repo_versions": 1 });
        get(&server, &repo, r).await;
        get(&server, &format!("{API}distributions/container/container/"), page(json!([]))).await;
        let (mut app, mut rx) = connected(&server).await;
        let k = Kind::Container(ContainerScreen::Content { version: v(2), kind: ContentKind::Tag });
        (app.screen, app.list) = (Screen::List(k.clone()), ListState::new(k));
        actions::run(&mut app, Act::Untag, json!({ "pulp_href": "/t/1/", "name": "1" }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Remove tag 1 from ns/web in a new version; the manifest stays.",
                "WARNING: retain_repo_versions = 1 and no distribution serves the current version of ns/web: Pulp deletes it after the new version.",
                "The content that leaves the new version then stays only in older versions that distributions serve; orphan cleanup deletes content that no version has."
            ]
        );
        assert_eq!(typed.as_deref(), Some("ns/web"));
    }

    #[tokio::test]
    async fn remove_image_needs_the_typed_repository_name() {
        let repo = format!("{API}repositories/container/container-push/1/");
        let (server, mut app, mut rx) = on_content(&repo, "ns/p", (2, 2, 3), ContentKind::Manifest, "remove_image/").await;
        actions::run(&mut app, Act::RemoveImage, json!({ "pulp_href": "/m/1/", "digest": DIGEST }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Remove image sha256:0123456789ab from push repository ns/p in a new version:",
                "the manifest, its tags and signatures, and the blobs and manifests that nothing else in the version uses."
            ]
        );
        assert_eq!(typed.as_deref(), Some("ns/p"));
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}remove_image/")).await, [json!({ "digest": DIGEST })]);
    }

    #[test]
    fn remove_image_is_offered_on_push_manifests_only() {
        let on = |repo: &str, kind| ContainerScreen::Content { version: format!("{repo}versions/1/"), kind }.actions();
        let (push, sync) = ("/pulp/api/v3/repositories/container/container-push/1/", "/pulp/api/v3/repositories/container/container/1/");
        assert_eq!(on(push, ContentKind::Manifest), [Act::Inspect, Act::Tag, Act::RemoveImage, Act::Labels]);
        assert_eq!(on(sync, ContentKind::Manifest), [Act::Inspect, Act::Tag, Act::Labels, Act::RemoveContent, Act::AddToRepo]);
        assert_eq!(on(sync, ContentKind::Tag), [Act::Inspect, Act::Untag, Act::Labels, Act::RemoveContent, Act::AddToRepo]);
        assert_eq!(on(push, ContentKind::Tag), [Act::Inspect, Act::Untag, Act::Labels]);
        for kind in [ContentKind::Blob, ContentKind::Signature] {
            assert_eq!(on(push, kind), [Act::Inspect, Act::Labels]);
        }
    }

    #[tokio::test]
    async fn read_only_mode_hides_the_container_content_actions() {
        let server = wiremock::MockServer::start().await;
        let (mut app, _rx) = connected(&server).await;
        let p = crate::config::Profile { url: server.uri(), auth: crate::config::AuthMethod::None, read_only: true, ..Default::default() };
        app.conn.as_mut().unwrap().client = crate::pulp::PulpClient::new("lab", &p, &app.cfg.settings).unwrap();
        let mut caps = Capabilities::default();
        caps.versions.insert("container".into(), "2.30.1".into());
        app.conn.as_mut().unwrap().caps = caps.into();
        let version = format!("{API}repositories/container/container-push/1/versions/1/");
        for kind in ContentKind::ALL {
            app.list.kind = Kind::Container(ContainerScreen::Content { version: version.clone(), kind });
            assert_eq!(app.available_actions(&json!({ "pulp_href": "/x/1/" })), [Act::Inspect], "{kind:?}");
        }
    }

    #[tokio::test]
    async fn labels_are_set_and_unset_by_the_form_and_gated_by_the_endpoint() {
        let tag = format!("{API}content/container/tags/1/");
        let version = format!("{API}repositories/container/container/1/versions/1/");
        let server = wiremock::MockServer::start().await;
        answer(&server, "POST", &format!("{tag}set_label/"), 200, json!({ "k": "v" })).await;
        answer(&server, "POST", &format!("{tag}unset_label/"), 200, json!({})).await;
        let (mut app, mut rx) = connected(&server).await;
        app.list.kind = Kind::Container(ContainerScreen::Content { version, kind: ContentKind::Tag });
        let row = json!({ "pulp_href": tag, "name": "1" });
        actions::run(&mut app, Act::Labels, row.clone());
        fill_and_submit(&mut app, &[("change", "set"), ("key", "k"), ("value", "v")]);
        settle(&mut app, &mut rx).await;
        actions::run(&mut app, Act::Labels, row.clone());
        fill_and_submit(&mut app, &[("change", "unset"), ("key", "k")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{tag}set_label/")).await, [json!({ "key": "k", "value": "v" })]);
        assert_eq!(bodies(&server, "POST", &format!("{tag}unset_label/")).await, [json!({ "key": "k" })]);
        let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
        assert!(notices.contains(&"label k set on 1: done".to_string()), "{notices:?}");

        // An empty value is refused in the form; a server without the endpoint gets the usual message.
        actions::run(&mut app, Act::Labels, row.clone());
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        form.fields.iter_mut().find(|f| f.key == "key").unwrap().value = "k".into();
        assert_eq!(submit(&mut app, &form), Err("Value is required to set a label".to_string()));
        let mut caps = Capabilities::default();
        caps.paths.insert("content/container/tags/".into());
        app.conn.as_mut().unwrap().caps = caps.into();
        actions::run(&mut app, Act::Labels, row);
        assert!(app.modal.is_none());
        let last = app.notices.back().map(|n| n.text.clone());
        assert_eq!(last.as_deref(), Some("not supported by this server: labels on container tags ({container_tag_href}set_label/)"));
    }

    #[tokio::test]
    async fn remove_names_what_pulp_removes_with_the_units() {
        let repo = format!("{API}repositories/container/container/1/");
        let (server, mut app, mut rx) = on_content(&repo, "ns/web", (5, 5, 6), ContentKind::Manifest, "remove/").await;
        let units = [format!("{API}content/container/manifests/1/"), format!("{API}content/container/manifests/2/")];
        app.list.marked.extend(units.iter().cloned());
        actions::run(&mut app, Act::RemoveContent, json!({ "pulp_href": units[0], "digest": DIGEST }));
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(
            lines,
            [
                "Remove 2 unit(s) from ns/web in a new version.",
                "Pulp also removes what only the removed units use: the manifest of a removed tag or the manifests of a removed list, with their blobs and signatures.",
                "A manifest that a remaining tag or list names stays."
            ]
        );
        assert_eq!(typed, None);
        assert!(bodies(&server, "POST", &format!("{repo}remove/")).await.is_empty(), "nothing is sent before a yes");
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}remove/")).await, [json!({ "content_units": units })]);
        let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
        assert!(notices.contains(&"removed 2 unit(s): now showing version 6".to_string()), "{notices:?}");
    }

    /// A task that made no version: Pulp removed nothing (`recursive_remove.py` keeps a manifest that a remaining tag or
    /// list names), or the tag was there already (`tag.py`). Each action says which.
    #[tokio::test]
    async fn no_new_version_says_what_pulp_did_per_action() {
        let repo = format!("{API}repositories/container/container/1/");
        let manifest = json!({ "pulp_href": format!("{API}content/container/manifests/1/"), "digest": DIGEST });
        for (act, action, fill, want) in [
            (
                Act::RemoveContent,
                "remove/",
                None,
                "remove 1 unit(s): no new version; Pulp removed nothing: a remaining tag or list names each unit, or the latest version lacks it",
            ),
            (Act::Tag, "tag/", Some(("tag", "v1")), "tagged v1: no new version (the latest version has it already)"),
        ] {
            let (server, mut app, mut rx) = on_content(&repo, "ns/web", (5, 5, 6), ContentKind::Manifest, action).await;
            let none = json!({ "pulp_href": format!("{API}tasks/1/"), "state": "completed", "created_resources": [] });
            let r = wiremock::ResponseTemplate::new(200).set_body_json(none);
            let at = wiremock::matchers::path(format!("{API}tasks/1/"));
            wiremock::Mock::given(wiremock::matchers::method("GET")).and(at).respond_with(r).with_priority(1).mount(&server).await;
            actions::run(&mut app, act, manifest.clone());
            if let Some(kv) = fill {
                fill_and_submit(&mut app, &[kv]);
            }
            settle(&mut app, &mut rx).await;
            let Some(Modal::Confirm { on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm: {act:?}") };
            yes(&mut app);
            settle(&mut app, &mut rx).await;
            let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
            assert!(notices.contains(&want.to_string()), "{act:?}: {notices:?}");
        }
    }

    #[tokio::test]
    async fn add_to_a_push_repository_is_refused_in_the_form() {
        let repo = format!("{API}repositories/container/container/1/");
        let push = format!("{API}repositories/container/container-push/2/");
        let (server, mut app, _rx) = on_content(&repo, "ns/web", (5, 5, 6), ContentKind::Tag, "add/").await;
        actions::run(&mut app, Act::AddToRepo, json!({ "pulp_href": format!("{API}content/container/tags/1/"), "name": "1" }));
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        set(&mut form, "target", &push);
        assert_eq!(submit(&mut app, &form), Err("a push repository has no add/: pick a container repository".to_string()));
        assert!(bodies(&server, "POST", &format!("{push}add/")).await.is_empty());
    }

    #[tokio::test]
    async fn add_sends_the_units_to_the_target_and_names_its_new_version() {
        let (repo, dst) = (format!("{API}repositories/container/container/1/"), format!("{API}repositories/container/container/2/"));
        let (server, mut app, mut rx) = on_content(&repo, "src", (1, 1, 1), ContentKind::Manifest, "add/").await;
        get(&server, &dst, json!({ "pulp_href": dst, "name": "dst" })).await;
        answer(&server, "POST", &format!("{dst}add/"), 202, json!({ "task": format!("{API}tasks/2/") })).await;
        let done =
            json!({ "pulp_href": format!("{API}tasks/2/"), "state": "completed", "created_resources": [format!("{dst}versions/4/")] });
        get(&server, &format!("{API}tasks/2/"), done).await;
        let unit = format!("{API}content/container/manifests/1/");
        app.list.marked.insert(unit.clone());
        actions::run(&mut app, Act::AddToRepo, json!({ "pulp_href": unit, "digest": DIGEST }));
        fill_and_submit(&mut app, &[("target", &dst)]);
        assert!(!app.list.marked.is_empty(), "the marks stay until the task succeeds");
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{dst}add/")).await, [json!({ "content_units": [unit] })]);
        assert!(app.list.marked.is_empty(), "the marks go after the success");
        let notices: Vec<_> = app.notices.iter().map(|n| n.text.clone()).collect();
        assert!(notices.contains(&"added 1 unit(s) to dst: version 4".to_string()), "{notices:?}");
    }

    async fn copy_form(server: &wiremock::MockServer) -> (crate::tui::app::App, Rx) {
        let (mut app, rx) = connected(server).await;
        app.list.kind = repos(RepoKind::Sync);
        (app, rx)
    }

    #[tokio::test]
    async fn copy_from_a_version_sends_the_source_version() {
        let server = wiremock::MockServer::start().await;
        let (dst, src) = (format!("{API}repositories/container/container/1/"), format!("{API}repositories/container/container/2/"));
        for path in ["copy_tags/", "copy_manifests/"] {
            answer(&server, "POST", &format!("{dst}{path}"), 202, json!({ "task": format!("{API}tasks/1/") })).await;
        }
        let (mut app, mut rx) = copy_form(&server).await;
        let row = json!({ "pulp_href": dst, "name": "dst" });
        actions::run(&mut app, Act::CopyContent, row.clone());
        fill_and_submit(&mut app, &[("what", "tags"), ("source", &src), ("number", "3"), ("names", "1, latest")]);
        settle(&mut app, &mut rx).await;
        let version = json!({ "source_repository_version": format!("{src}versions/3/"), "names": ["1", "latest"] });
        assert_eq!(bodies(&server, "POST", &format!("{dst}copy_tags/")).await, [version]);
        actions::run(&mut app, Act::CopyContent, row);
        fill_and_submit(&mut app, &[("what", "manifests"), ("source", &src), ("digests", DIGEST)]);
        settle(&mut app, &mut rx).await;
        let latest = json!({ "source_repository": src, "digests": [DIGEST] });
        assert_eq!(bodies(&server, "POST", &format!("{dst}copy_manifests/")).await, [latest]);
    }

    /// Pulp's `source_repository` takes container repositories only, so a copy from the latest of a push repository
    /// names that version.
    #[tokio::test]
    async fn copy_from_the_latest_of_a_push_repository_sends_its_latest_version() {
        let server = wiremock::MockServer::start().await;
        let (dst, src) = (format!("{API}repositories/container/container/1/"), format!("{API}repositories/container/container-push/2/"));
        answer(&server, "POST", &format!("{dst}copy_tags/"), 202, json!({ "task": format!("{API}tasks/1/") })).await;
        answer(&server, "GET", &src, 200, json!({ "pulp_href": src, "latest_version_href": format!("{src}versions/5/") })).await;
        let (mut app, mut rx) = copy_form(&server).await;
        actions::run(&mut app, Act::CopyContent, json!({ "pulp_href": dst, "name": "dst" }));
        fill_and_submit(&mut app, &[("what", "tags"), ("source", &src), ("names", "1")]);
        settle(&mut app, &mut rx).await;
        let version = json!({ "source_repository_version": format!("{src}versions/5/"), "names": ["1"] });
        assert_eq!(bodies(&server, "POST", &format!("{dst}copy_tags/")).await, [version]);
    }

    #[tokio::test]
    async fn tags_take_no_digests_and_manifests_take_no_names() {
        let server = wiremock::MockServer::start().await;
        let (dst, src) = (format!("{API}repositories/container/container/1/"), format!("{API}repositories/container/container-push/2/"));
        let (mut app, _rx) = copy_form(&server).await;
        let row = json!({ "pulp_href": dst, "name": "dst" });
        let wrong = [
            ("tags", "digests", DIGEST, "digests and media types are for manifests: leave them empty to copy tags"),
            ("tags", "media_types", "application/a", "digests and media types are for manifests: leave them empty to copy tags"),
            ("manifests", "names", "latest", "tag names are for tags: leave them empty to copy manifests"),
        ];
        for (what, key, value, error) in wrong {
            actions::run(&mut app, Act::CopyContent, row.clone());
            let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
            for (k, v) in [("what", what), ("source", src.as_str()), (key, value)] {
                set(&mut form, k, v);
            }
            assert_eq!(submit(&mut app, &form), Err(error.to_string()), "{what} {key}");
        }
        assert!(bodies(&server, "POST", &format!("{dst}copy_tags/")).await.is_empty());
    }

    #[tokio::test]
    async fn an_unknown_media_type_is_refused() {
        let server = wiremock::MockServer::start().await;
        let (dst, src) = (format!("{API}repositories/container/container/1/"), format!("{API}repositories/container/container-push/2/"));
        let (mut app, _rx) = copy_form(&server).await;
        let mut caps = Capabilities::default();
        caps.refs.insert(("ManifestCopy".into(), "media_types".into()), "MediaTypesEnum".into());
        caps.enums.insert("MediaTypesEnum".into(), vec!["application/a".into(), "application/b".into()]);
        app.conn.as_mut().unwrap().caps = caps.into();
        actions::run(&mut app, Act::CopyContent, json!({ "pulp_href": dst, "name": "dst" }));
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        let help = form.fields.iter().find(|f| f.key == "media_types").map(|f| f.help.clone());
        assert_eq!(help.as_deref(), Some("comma-separated; empty = all; Pulp takes: application/a, application/b"));
        for (k, v) in [("what", "manifests"), ("source", src.as_str()), ("media_types", "application/a, text/bogus")] {
            set(&mut form, k, v);
        }
        assert_eq!(submit(&mut app, &form), Err("unknown media type text/bogus: Pulp takes application/a, application/b".to_string()));
        assert!(bodies(&server, "POST", &format!("{dst}copy_manifests/")).await.is_empty());
    }

    const SERVICE: &str = "/pulp/api/v3/signing-services/0190/";

    /// An app on the repositories screen `kind`; the server lists `serving` distributions of the repository `repo`.
    async fn on_repos(kind: RepoKind, repo: &str, serving: serde_json::Value) -> (wiremock::MockServer, crate::tui::app::App, Rx) {
        let server = wiremock::MockServer::start().await;
        get(&server, &format!("{API}distributions/container/container/"), serving).await;
        answer(&server, "POST", &format!("{repo}sign/"), 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let (mut app, rx) = connected(&server).await;
        app.list.kind = repos(kind);
        (server, app, rx)
    }

    #[tokio::test]
    async fn sign_asks_for_the_future_base_path_only_when_pulp_needs_it() {
        let repo = format!("{API}repositories/container/container/1/");
        let row = json!({ "pulp_href": repo, "name": "web", "manifest_signing_service": null });
        let one = page(json!([{ "pulp_href": "/d/1/", "base_path": "ns/web" }]));
        let (server, mut app, mut rx) = on_repos(RepoKind::Sync, &repo, one).await;
        actions::run(&mut app, Act::Sign, row.clone());
        settle(&mut app, &mut rx).await;
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        assert!(form.fields.iter().all(|f| f.key != "future_base_path"));
        assert_eq!(form.notes, ["Pulp signs for ns/web, the base path of its one distribution."]);
        assert_eq!(form.validate(), Err("Manifest signing service is required".into()));
        set(&mut form, "service", SERVICE);
        assert_eq!(form.validate(), Ok(()));
        submit(&mut app, &form).unwrap();
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}sign/")).await, [json!({ "manifest_signing_service": SERVICE })]);

        // Two distributions (or none): Pulp wants the path.
        let two = page(json!([{ "pulp_href": "/d/1/", "base_path": "ns/web" }, { "pulp_href": "/d/2/", "base_path": "ns/web2" }]));
        let (server, mut app, mut rx) = on_repos(RepoKind::Sync, &repo, two).await;
        actions::run(&mut app, Act::Sign, row);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Form { mut form, mut submit }) = app.modal.take() else { panic!("no form") };
        assert!(form.notes.is_empty());
        assert_eq!(form.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["service", "future_base_path", "tags"]);
        set(&mut form, "service", SERVICE);
        assert_eq!(form.validate(), Err("Future base path is required".into()));
        set(&mut form, "future_base_path", "ns/web");
        assert_eq!(form.validate(), Ok(()));
        submit(&mut app, &form).unwrap();
        settle(&mut app, &mut rx).await;
        let want = json!({ "manifest_signing_service": SERVICE, "future_base_path": "ns/web" });
        assert_eq!(bodies(&server, "POST", &format!("{repo}sign/")).await, [want]);
    }

    #[tokio::test]
    async fn sign_needs_no_service_when_the_repository_has_one_and_sends_the_tags() {
        let repo = format!("{API}repositories/container/container-push/1/");
        let row = json!({ "pulp_href": repo, "name": "p", "manifest_signing_service": SERVICE });
        let one = page(json!([{ "pulp_href": "/d/1/", "base_path": "ns/p" }]));
        let (server, mut app, mut rx) = on_repos(RepoKind::Push, &repo, one).await;
        actions::run(&mut app, Act::Sign, row);
        settle(&mut app, &mut rx).await;
        fill_and_submit(&mut app, &[("tags", "1, latest")]);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}sign/")).await, [json!({ "tags_list": ["1", "latest"] })]);
    }

    #[test]
    fn remove_signatures_is_offered_on_push_repositories_only() {
        use crate::tui::kinds_container::ContainerScreen as C;
        assert!(C::Repos(RepoKind::Push).actions().contains(&Act::RemoveSignatures));
        assert!(!C::Repos(RepoKind::Sync).actions().contains(&Act::RemoveSignatures));
        assert!(C::Repos(RepoKind::Sync).actions().contains(&Act::Sign));
        assert!(C::Repos(RepoKind::Push).actions().contains(&Act::Sign));
    }

    #[tokio::test]
    async fn remove_signatures_confirms_the_key_and_sends_it() {
        let repo = format!("{API}repositories/container/container-push/1/");
        let (server, mut app, mut rx) = on_repos(RepoKind::Push, &repo, page(json!([]))).await;
        answer(&server, "POST", &format!("{repo}remove_signatures/"), 202, json!({ "task": format!("{API}tasks/1/") })).await;
        let latest = format!("{repo}versions/2/");
        get(&server, &repo, json!({ "pulp_href": repo, "name": "ns/p", "latest_version_href": latest })).await;
        let done =
            json!({ "pulp_href": format!("{API}tasks/1/"), "state": "completed", "created_resources": [format!("{repo}versions/3/")] });
        get(&server, &format!("{API}tasks/1/"), done).await;
        actions::run(&mut app, Act::RemoveSignatures, json!({ "pulp_href": repo, "name": "ns/p", "latest_version_href": latest }));
        fill_and_submit(&mut app, &[("key_id", "0xABCD")]);
        settle(&mut app, &mut rx).await;
        let Some(Modal::Confirm { lines, typed, on_yes: Some(yes), .. }) = app.modal.take() else { panic!("no confirm") };
        assert_eq!(lines, ["Remove the signatures of key 0xABCD from ns/p in a new version."]);
        assert_eq!(typed, None, "no version goes: a yes is enough");
        assert!(bodies(&server, "POST", &format!("{repo}remove_signatures/")).await.is_empty(), "nothing is sent before a yes");
        yes(&mut app);
        settle(&mut app, &mut rx).await;
        assert_eq!(bodies(&server, "POST", &format!("{repo}remove_signatures/")).await, [json!({ "signed_with_key_id": "0xABCD" })]);
    }
}
