# User guide

## Layout

```
 pulp-tui | server: lab (https://pulp…) | user: admin  READ-ONLY  PRODUCTION | jobs 1 | tasks 2 active
┌ Screens ─────────┐┌ <screen title> [items, filter, sort, marks] ─┐┌ Details ───────────────┐
│▶ Dashboard       ││ ▶ row                                         ││ explanation + full JSON│
│  Servers         ││   row                                         ││                        │
│ CONTENT          ││                                               ││                        │
│  …               ││                                               ││                        │
└──── ▼ 20 more ───┘└───────────────────────────────────────────────┘└────────────────────────┘
 key hints
 [ok] last notification  (or the running operation and its progress)
```

* The header shows the active server. A read-only profile shows a yellow tag. A production
  profile makes the header red.
* The screen list puts the screens in groups: Content, Lifecycle, Admin and System. It scrolls
  with the cursor; `▲ n` and `▼ n more` on its border count the screens out of view.
* In the screen list, `x` hides the screen under the cursor, or shows it again. The list is saved
  as `hidden_screens` in `[settings]` of the config file (you can also edit it there). `.` shows
  the hidden screens too, dim and marked `×`. The palette always lists all screens. Dashboard and
  Servers cannot be hidden. The save keeps the comments in the file (see "Server profiles").
* A narrow terminal hides the screen list (use the palette) and the details pane. Below 60x15 the
  UI asks for a larger terminal.
* `▶` and reverse video show the selection, so it does not depend on color.

## Common rules

These rules apply to all screens. The screen sections do not repeat them.

* **Read-only profile.** The action menu marks with `*` each action that changes Pulp or a
  shared database. A read-only profile does not show these actions. See "What is shared" for
  the Content View rules.
* **Production profile.** Rollbacks, promotions, *Restore as latest* and Importer imports ask
  you to type the object name.
* **Destructive actions.** pulp-tui loads the impact first (what serves the object, what it
  deletes). Then you type the shown name to confirm.
* **Capabilities.** A form field shows only when the server has it, and is sent only when you set
  or change it. An action that needs a missing endpoint shows
  `not supported by this server: <feature>` and sends nothing. A screen that the server does not
  have offers no actions; its keys show that message.
* **Edit** sends only the changed fields. Clear a field to remove the setting, or to return to the
  server default.
* **Secret fields** (passwords, keys, tokens, headers) never show their value. On edit, empty keeps
  the server value and `-` clears it.
* **Tasks.** An action that starts a Pulp task waits for the task. The notice then gives the
  result, for example the new version number.
* **Errors.** An error is a notice in the footer. An action error of more than one line (for
  example the list of objects that **J** on Servers did not create) also opens in a text view, one
  line each. The error of a read (for example the Dashboard reload) is only a notice.
* **Signing service pickers** list the signing services of all plugins. Pulp refuses a service of
  the wrong type.
* **Content View objects** belong to pulp-tui: snapshot repositories (`pulp-tui-cv-<view>-<repo>`,
  label `pulp_tui_cv`) and Content View distributions. The Pulp screens do not edit, sync, upload
  to, copy into, reclaim or restore a snapshot repository, change its content, or delete it, its
  versions or its publications. Use the Content View actions of the database that owns the
  object: the refusal names it (label `pulp_tui_db`).
* **Dialogs of background jobs** wait until the open dialog closes (the footer shows
  `N dialog(s) waiting`). A new dialog ignores keys for 0.3 s.

### Three kinds of cancel

1. **Esc on a loading list** cancels the HTTP request. Esc does not stop an operation (sync,
   publish, replication, upload).
2. **Quit** or **Connect** stops waiting for client operations, so both ask first. Pulp tasks
   continue, and the Task Center attaches them again at the next start. When a task cannot be read
   for about two minutes, the operation ends with `could not read task …, it may still be running`.
   This is not a failure. Connect also closes an open form, menu or confirmation, and leaves a list
   of one object (roles of a user, versions of a view) for the Dashboard: that object belongs to
   the previous server. Until the new server answers, its screens offer no action.
3. **X on Tasks** asks Pulp to cancel a task or a task group. The Task Center then shows the state
   that Pulp reports, and reads the task again at once. When pulp-tui cannot read the state after
   the request, the cancel is still requested; a warning tells you that the state was not read.

## Keys

| Key                                   | Action                                                   |
| ------------------------------------- | -------------------------------------------------------- |
| `Tab`                                 | move focus between the screen list and the main area     |
| `:` / `Ctrl-P`                        | command palette (see below)                              |
| `?`                                   | help (`j k g G Ctrl-D Ctrl-U` scroll, `Esc` closes)      |
| `N`                                   | notification log                                         |
| `q` / `Ctrl-C`                        | quit (`q` asks first while client operations run)        |
| `↑ ↓ j k PgUp PgDn Ctrl-D Ctrl-U g G` | move                                                     |
| `h` / `l`                             | go to the screen list / open the selected screen         |
| `Enter`                               | action menu: shortcut of each action, `*` marks a change |
| `/`                                   | search (empty clears)                                    |
| `s` / `S`                             | sort the current page by the next column / reverse       |
| `n` / `p`                             | next / previous page (100 items)                         |
| `Space`                               | mark the item (compare, bulk remove, add or delete)      |
| `t`                                   | toggle the type or the sub-list of the screen            |
| `r`                                   | refresh                                                  |
| `Esc`                                 | cancel a loading request, clear the marks, or go back    |

* **Search** is server-side on Pulp lists, and local on pulp-tui screens such as Content Views. A
  list that the API cannot filter (Versions, Publications) says `this list has no search`.
* **Palette:** go to a screen, connect to a server, or dismiss finished tasks. It opens in filter
  mode (`-- FILTER --`): type to filter, `Ctrl-J/K` or `Ctrl-N/P` move. `Esc` goes to move mode
  (`j k g G`), `/` filters again, a second `Esc` closes.
* **Bulk delete:** on Repositories, Remotes and Distributions, **d** with marked items deletes all
  the marked items. One confirm lists the impact of each item. Type `delete N <what>`, for example
  `delete 3 repositories`. A mark goes away only when the delete task of its item completed. An
  item whose delete fails, or whose task fails or is canceled, stays marked. On the container
  screens, **d** deletes only the item under the cursor, also when items are marked.
* **Object roles (B):** on repositories, remotes, alternate sources, publications,
  distributions, content guards, groups, server tasks, task schedules, uploads and upstream
  Pulps. The form shows who holds which role on the object, and your permissions on it. Then
  **add** or **remove** one role (from the role list) for the users and groups that you pick.
  An owner or admin role, and a removal from your own account, ask first. Pulp refuses a role
  without a permission for the object, a role that a user already has, and the removal of a
  role that a user does not have. On a type without object roles (an x509 or RHSM content
  guard), pulp-tui says that the server does not support it. In read-only mode **B** shows the
  roles and your permissions only, with no add or remove.
* Lists keep 5 rows of margin above and below the selected row.

**Forms** open in move mode:

* `j k`, `Tab` or `↑ ↓` change the field. `h l`, `← →` or `Space` change a choice. `Space`
  toggles a checkbox.
* `i` or `Enter` edits a text field (`-- EDIT --`). `Enter` then goes to the next field, or
  submits on the last one. `Esc` stops editing. `Enter` on a choice or checkbox, and `Enter`
  in a picker, also go to the next field; on the last field they stay. A next text field is
  edited at once. On a choice, checkbox or picker, the keys that you type after `Enter` without
  a pause of 0.3 s do nothing (also `Backspace`, arrows, `Esc` and `Ctrl-S`), so keys typed
  ahead never change them and the form never sends a value that you did not see. The form footer
  shows `-- WAIT --` in that time. Each key starts the pause again, also `Ctrl-S`: press it once
  after the footer is back.
* `Ctrl-S` submits from both modes, also from an open picker. `Esc` in move mode cancels.
* A form with one text, secret or number field opens in edit mode.
* Text editing (also in search): `← →`/`Ctrl-B Ctrl-F` one character, `Alt-B Alt-F`/`Ctrl-← Ctrl-→`
  one word, `Home End`/`Ctrl-A Ctrl-E` start or end. `Backspace`/`Delete` delete one character,
  `Ctrl-W` the word before the cursor, `Ctrl-U`/`Ctrl-K` all text before/after the cursor.

**Pickers** (a field shown as `[ value ▾ ]`) pick an existing object from the server:

* `Enter` or `Space` opens the list in move mode: `j k`/`↑ ↓` one row, `g G` first or last row,
  `Ctrl-D Ctrl-U`/`PgDn PgUp` 10 rows.
* A letter other than `j` or `k` on the closed field opens the list in filter mode with that
  letter. `/` also starts filter mode, where `Ctrl-J/K`, `Ctrl-N/P` and the arrows move. `Esc`
  returns to move mode, and `Esc` in move mode closes the list and keeps the old value.
* `Enter` selects and goes to the next field. It does not submit.
* In a multi-select list, `Space` marks items. `Enter` takes the marked items, or the selected
  item when none is marked.
* `Backspace` on the closed field clears it.
* When the list cannot load, the popup shows the error, and `Enter` takes the typed text.

**Confirmations:** `y`/`Enter` confirms, `n`/`Esc` cancels. `j k g G Ctrl-D Ctrl-U ↑ ↓ PgUp PgDn
Home End` scroll a long preview. When you must type a name, letters type, so only `Ctrl-D`/
`Ctrl-U`, `PgUp`/`PgDn`, `Home`/`End` and the arrows scroll.

## Screens

### Dashboard

Server health (database, Redis, workers, content apps, storage), the current user, plugins with
versions, capabilities, and counts of repositories, distributions, content, tasks, Content Views
and environments. It says if the Content Views are in the local file or in a shared database, and
shows the shared database scope (see "What is shared").

A count shows `...` until its request returns. `r` refreshes health, versions and counts. The
capability marks change only with a new Connect. The Dashboard also refreshes when a tracked task
ends.

### Servers

The profiles of the config file. See "Server profiles" and "Content View database".

* **o** connect. **T** test the connection (user, content origin, plugin versions).
* **c** / **e** create / edit. An edit of the connected profile applies **Read-only** and
  **Production** at once; the other fields apply at the next Connect.
* **d** removes the profile from the config. It does not change Pulp or the Content View
  database, and the dialog names the database that keeps the definitions. The profile of the
  session cannot be removed: connect to another profile first.
* **K** stores a secret in the system keyring. When the profile uses a database (its own or the
  top-level `[database]`), it asks if the secret is for the "Pulp server" or the "database".
* **E** / **I** export / import Content View definitions, as `export-cv` and `import-cv`. **I**
  writes to the database of the profile, so with a shared database a read-only profile cannot
  import. **E** reads the current repository names from the server of the selected profile. **I**
  imports into the connected server: it finds the repositories there by name.
* **X** exports the repository and remote definitions of the selected profile's server, as
  `export-repos`. A text view shows the `note:` lines.
* **J** imports such a file into the connected server, as `import-repos`. It first shows the plan
  (`create N, keep M existing`), then creates the objects after you confirm.

The form has three database fields: **Database**, **Database secret** and **Database CA**.
**Database** shows what the profile uses now. Type `local` (or the local file path) for the local
file, a path such as `/srv/cv.db` for SQLite (saved as `sqlite:///srv/cv.db`), or a `postgres://`
or `sqlite://` URL. Never put a password in the URL. An unchanged field adds no database block.

**Connect** opens the Content View database in the background. A database without a current
schema asks `Migrate database of <profile>?` (see "Migrate"). A save with a new database asks the
same. A changed database location asks `Database of <profile> changes` (see "Change the database
of a profile").

### Repositories (RPM, File, Deb)

Columns: name, latest version, default remote, retention, description. The Deb screen needs
pulp_deb. The list hides Content View snapshot repositories; `t` shows them (the title then shows
`snapshots shown`).

* **v** versions. **o** content of the latest version. **H** sync history (tasks that touched the
  repository). **i** full JSON.
* **f** sync. Choose the remote and the policy: RPM `additive`, `mirror_complete`,
  `mirror_content_only`; File and Deb `additive`, `mirror`. The Remote field shows the default
  remote; untouched or empty, the sync uses the default remote by its href, of any type (also a
  ULN or Git remote). A repository without a default remote needs a picked one; the form says so
  and sends nothing. Edit sends the remote only when you change it. A mirror policy
  shows a warning first. It also says when the sync makes a publication: RPM `mirror_complete`
  and File `mirror` (Deb `mirror` makes none). A File `mirror` sync from a Git remote makes the
  new version, then its task fails (pulp_file has no manifest to publish): the warning says so,
  also for a remote name that you typed because the picker could not load (pulp-tui finds the
  remote by name, as the sync does); use `additive`. With **Retain versions** 1, Pulp deletes the current version after the
  sync, unless a distribution serves it: then the warning says so and you type the repository
  name (on a Content View sync, the names of those repositories). Options:
  * **Optimize** (default on): turn it off for a full re-sync.
  * **Skip srpm**, **Skip treeinfo** (RPM): do not download source packages or `.treeinfo`.
  * The form refuses what Pulp refuses: skip types with `mirror_complete`, `mirror_complete` with
    autopublish on, and a mirror policy with **retain package versions** above 0.
* **u** uploads a local file: an RPM package, File content with its relative path, or Deb
  content. Large files go in chunks with progress. pulp-tui verifies the server digest and
  deletes a failed chunked upload. The message names the new content and the new version.
  * Deb **Kind**: `auto` (default) takes the kind from the file name: a `.deb` is a package, a
    `.udeb` an installer package and a `.dsc` a source package. Any other file needs a Kind:
    `generic` uploads it as generic content at **Relative path** (default: the file name). The
    form refuses a field of another kind, and a kind whose endpoint the server does not have.
  * A source package needs the files that its `.dsc` lists (`Checksums-Sha256`) in the directory
    of the `.dsc`. pulp-tui uploads each file that Pulp does not have yet (same sha256) and the
    `.dsc` as artifacts, then makes the source package. Artifacts need the right to create
    artifacts (by default, an admin only). Pulp keeps one source package per Source and
    Version and adds that one: pulp-tui refuses a rebuilt `.dsc` with the same Version before
    any change. Give a rebuilt package a new Version.
  * **Overwrite** (default on, as Pulp): the new content replaces other content of the repository
    with the same key (File: the relative path; RPM: name, version, release, architecture and
    location). Off: the task fails instead, and the repository does not change.
  * Deb: **Distribution** and **Component** name the release that lists the package (empty =
    `pulp` and `upload`, the pulp_deb defaults). Pulp adds the release records to the new
    version and sets the `pool/` path. A structured publication serves the package under
    `dists/<distribution>/<component>/`.
* **U** (RPM) uploads a comps.xml. Its package groups, categories, environments and langpacks go
  into a new version. **Replace** first removes the comps units of the repository. With
  **Retain versions** 1 Pulp then deletes the current version, unless a distribution serves it:
  the confirm says so and you type the repository name.
* **A** (RPM) uploads one advisory: a JSON file with the fields of an updateinfo record. `id`,
  `issued` and `updated` are required, and each package needs `sum_type` (for example `sha256`).
  Example: `tests/fixtures/advisory.json`.
* **M** (RPM) makes module content in the repository (a new version). Pick the kind (`modulemd`,
  `modulemd_defaults` or `modulemd_obsoletes`; only those that the server takes), then fill its
  required fields. A field marked `(JSON)` takes JSON, for example `["x-0:1.0-1.noarch"]`; a field
  with `empty = ...` can stay empty and goes as that value (`null`, `[]` or `{}`). **snippet** is the YAML document that a publication
  writes into `modules.yaml` unchanged, on one line: `--- {document: modulemd, version: 2, ...}`. A
  modulemd made here lists no packages.
* **P** publishes the latest version. It always makes a new publication, with the repository
  settings of that moment. The form has the publication options of **c** on Publications
  (without **Checkpoint**); empty uses the repository setting, so `Ctrl-S` at once publishes as
  before.
* **D** distributes: pin the latest version (publication), or follow the repository latest. Pulp
  cannot pin a checkpoint distribution: **D** refuses it before any change (see Distributions).
  The form fills in the repository name, so a second **D** (also on Versions and Publications)
  hits the distribution that the first one made. When a distribution with that name exists, the
  confirm shows what it serves now and what it will serve; type the distribution name to
  re-point it. Esc changes nothing. A new distribution needs no confirm.
* **P** and **D** on Deb ask for an optional signing service (empty = the keys of the repository).
  **P** also asks for the kind: `apt`, or `verbatim` (see Publications).
  **D** reuses a publication only when its signing service is the same. On RPM, **D** never
  reuses a publication when the repository has a metadata signing service: Pulp signs a new one.
* **D** with a pinned version, **b** (rollback) and a distribution edit that pins a version reuse
  a publication of that version only when it is as pulp-tui makes it: no one but your Pulp user
  has a role on it, and its publish settings are those of a new one (RPM: the repository's
  `repo_config`, checksum, compression and layout). Anyone who may view the repository and has a
  publication creator role can publish its versions with other settings, for example
  `gpgcheck` off. Such a publication is skipped: pulp-tui makes its own, and the preview and the
  result say why (`publication ... is not reused: user eve has role ... on it`). **P** always
  makes a new publication.
* **C** copies content from another repository, with the filter rules of Content Views (see
  "Filters"). RPM can copy dependencies. With filter rules, RPM takes what a Content View filter
  takes: the chosen packages, each advisory whose packages are all chosen, and the comps, modules
  and other metadata as they are (added after the packages; the confirm counts them). Advisories
  of the dependencies are not added. Filter rules that select nothing give a warning, and nothing
  is sent. A Deb copy is structured: it also copies the Release,
  component and architecture records, and does not solve dependencies. A large selection goes in
  batches, as for **x** and **a** on Content.
* **R** reclaims disk space. Pulp deletes the stored files of synced content, also of units that
  other repositories have (Content View snapshots, copies, syncs of the same upstream): those
  repositories lose the files too. The content stays in every version. Pulp downloads a file again
  from the remote when a client asks, so the upstream must still serve it. Uploaded content keeps
  its files. A form asks which versions keep their files (`3,4`; empty = none). The confirm shows
  the default remote and its download policy, and names the other repositories that have some of
  the first 200 units of the latest version. Type the repository name to start.
* **O** (RPM) prunes old packages of the marked repositories (else of the selected one). A package
  goes when the repository has a newer version of it (same name and architecture) and it came into
  the repository more than **Keep days** ago (default 14; 0 keeps only the newest). pulp-tui runs
  Pulp's dry run first; the confirm shows how many packages each repository loses (Pulp names them
  only in its debug log). Type the repository name (several: `prune 2 repositories`). Each
  repository gets a new latest version without them; older versions keep them, but with
  **Retain versions** 1 Pulp deletes the current version, unless a distribution serves it (the
  confirm then says so). A dry run that finds nothing ends with a notice. Content View snapshot repositories are refused. Some pulp_rpm
  versions (for example 3.34.0 with pulpcore 3.95.3; fixed in 3.35.0, 3.32.15, 3.29.13 and
  3.27.14) make the new version but keep the packages in it; the result then says that the new
  version still has them. Upgrade pulp_rpm to fix it.
* **c** / **e** / **d** create / edit / delete. Delete names each distribution that serves the
  repository, a version or a publication of it.
* **e** with a lower **Retain versions**: Pulp deletes old versions and their publications as soon
  as it saves the value. It keeps the versions that a distribution serves and the newest others.
  The confirm lists the versions that go; type the repository name to save. Esc sends nothing. A
  higher value that deletes nothing, an empty value and an edit of other fields save at once.

All types have **Retain checkpoints**: the number of checkpoint publications that Pulp keeps (empty
= all). A lower value clears the checkpoint flag of the older ones as soon as Pulp saves it: a
checkpoint distribution no longer serves them at `<base path>/<timestamp>/`. The confirm lists
them, as for **Retain versions**.

RPM fields:

* **Retain package versions**: the versions of each non-modular package (name and architecture)
  that a new repository version keeps; older ones go. `0` or empty = all (empty on edit removes the limit).
* **Checksum type** of the published metadata and packages (`sha256` or stronger).
* **Metadata compression**: `zstd`, `gz` or `none`.
* **Package layout**: `nested_alphabetically` (`Packages/<letter>/`), `flat` or `nested_by_digest`.
* **Repo config (JSON)** for the generated `.repo` file, for example `{"gpgcheck": 1}`.
* **OSV config (JSON)** (pulp_rpm 3.39): the ecosystems of a vulnerability scan (**V** on
  Versions), for example `[{"name": "Rocky Linux", "releases": ["9"]}]`. Empty removes it. Pulp
  keeps it in the label `osv.rpm.config`, which **Labels** does not show: a label edit keeps it.
* **Metadata signing service**: signs `repomd.xml` of each publication.
* **Package signing service**: signs the packages that an upload or a modify adds (not a sync or a
  copy). **Package signing fingerprint**: `v4:<hex fingerprint>` or `keyid:<16 hex>`.

A Content View snapshot copies these fields from its source, except the package signing fields.

Deb fields:

* **Signing service (Release)**: signs the `Release` file of a publication without its own signing
  service.
* **Per-release signing services**: `release=signing service href,...`, for example
  `bookworm=/pulp/api/v3/signing-services/<id>/`.
* **Package signing service**: signs the `.deb` packages that an upload or a modify adds (not in
  pulp_deb 3.8 and older). **Package signing fingerprint**: `v4:<hex>` or `keyid:<16 hex>`.
* **Per-release package fingerprints**: `release=fingerprint,...`.
* **Publish upstream Release fields** (default on): a publication uses the version, origin, label
  and description of the upstream `Release`.
* **Excluded package metadata fields**: `field,...`, for example `Phased-Update-Percentage`. A
  publication leaves them out of the `Packages` indices.

On edit, a release that you remove from a per-release list loses its override. A `Release` file is
signed by the service of the publication, else the per-release service, else the service of the
repository. A Deb distribution serves at `<content URL>/dists/<distribution>/...`.

### Container repositories (pulp_container)

Screen **Container Repos**. It needs pulp_container (the `status/` component `container`). `t`
toggles two screens: **Container Repositories** (sync repositories) and **Container Push
Repositories**. Columns are the same as on the other repository screens. pulp-tui does not build
images and does not push or pull them: use podman for that (`podman push`, `podman pull`).

A **sync** repository has a default remote and gets its content from a sync, a copy or an add. A
**push** repository gets its content from a push to the registry. Pulp makes it on the first
push, and removes it with its distribution, so a push repository has no **c** and no **d**.
What a push makes depends on the server:

* pulp_container 2.30 (pulpcore 3.125): a container (sync) repository.
* pulp_container 2.22 and 2.27 (pulpcore 3.63 and 3.95): a push repository.

Sync repository keys:

* **v** versions. **o** the tags of the latest version. **H** sync history. **i** full JSON.
  **B** object roles.
* **f** sync. Choose the remote (empty = the default remote; a repository without one needs a
  picked remote), the policy (`additive` or `mirror`) and **Signed only** (sync only the
  manifests that have a signature). A `mirror` sync shows a warning first. With **Retain
  versions** 1, Pulp deletes the current version after the sync, unless a distribution serves
  it: you then type the repository name.
* **C** copies the tags or the manifests of another container repository, or of one of its
  versions, into this repository (a new version). The tags or manifests come with what they need.
* **K** signs the images with a signing service. **Tags**: empty = all. **Future base path**:
  Pulp signs for the base path of the distribution that serves the repository, and refuses the
  field, when exactly one distribution serves it. With none or several, the form needs it.
* **c** / **e** / **d** create / edit / delete. Fields: name, description, default remote,
  **Retain versions**, manifest signing service, labels. A lower **Retain versions** lists the
  versions that Pulp deletes at once, and you type the repository name, as for the other types.
  Delete names the number of versions and each distribution that serves the repository.

Push repository keys: **v**, **o**, **i** and **B** as above, **K** sign, **e** edit, and
**X** removes the signatures of one key (**Key id**: the `key_id` column of the signatures) in a
new version.

Versions of a container repository: **o** content, **m** compare, **F** repair, **d** delete,
**O** prune orphans (as for RPM, File and Deb). The versions of a push repository are read-only:
they have no **F** and no **d**. Pulp makes a new version with each push, and its access policy
for push repository versions allows only list and read.

The **Content** screen of a container version has the title `Container tags of <repository>@v<n>`.
`t` cycles tags, manifests, blobs and signatures. **i** full JSON, **L** sets or unsets a label
(a label key and a value; the server needs the `set_label/` endpoint).

* Tags: **u** removes the tag (a new version; the manifest stays).
* Manifests: **T** tags the manifest (a tag with that name on another manifest moves to this
  one). **X** (push repositories only) removes the image: the manifest, its tags and signatures,
  and the blobs and manifests that nothing else in the version uses. You type the repository name.
* Tags and manifests of a sync repository: **x** removes the marked units, with what only they
  use, and **a** adds them to another sync repository. A removed tag takes its manifest, a
  removed manifest list its manifests, each with its blobs and signatures. A manifest that a
  remaining tag or list names stays, also when you marked it: to remove a tagged manifest, remove
  its tags. When Pulp removes nothing, the notice says so and names this reason.

Each change of the content makes a new version of the **latest** version. On an older version
the confirm says so: `NOTE: this changes the LATEST version 5 of <repository>, not the version 3
shown here.` When the new version makes Pulp delete the current one (**Retain versions** 1 and
no distribution serves it), the confirm says so and you type the repository name.

### Remotes

`t` toggles RPM, RPM ULN, File, File Git, Deb, Container, Pull-through. A type that the server
lacks is skipped, the same for every type: for example Deb on a server without pulp_deb, or
Container and Pull-through without pulp_container. **c** / **e** / **d** create / edit / delete, **i** full JSON. The form shows only the fields of the server's schema
for the type. Delete lists the repositories that use the remote. Pulp does not delete a remote that an alternate
content source (ACS) uses, so pulp-tui refuses it (also in a bulk delete) and names the ACS:
delete them or change their remote first. An ACS takes only RPM, File and Deb remotes, never a
ULN or Git remote.

The Remote field of a repository and of a sync lists the remotes of both types of the plugin;
the note `ULN` or `Git` marks the second type.

* **URL**: `http://`, `https://`, or `file://` under the server's `ALLOWED_IMPORT_PATHS`. File: the
  URL of `PULP_MANIFEST`. Deb: the archive base URL (the directory with `dists/`).
* Download policy, TLS validation, concurrency, rate limit, labels.
* Secret fields: CA, client certificate and key (local file paths; pulp-tui uploads the content),
  username, password, SLES token (RPM), **Headers** (`Name: value; Name: value`, for example
  `Authorization: Bearer <token>`).
* **Proxy**: `http://` or `https://` with host and port, for example `http://proxy.corp:3128`.
* **Total / connect / socket connect / socket read timeout** (seconds, also decimal: `2.5`; the
  edit form shows them as the server stores them), **Max retries** after a download failure
  (server default 3).

RPM ULN fields (Oracle Unbreakable Linux Network; the screen says when the server has no
`remotes/rpm/uln/`):

* **URL**: `uln://` and the channel label, for example `uln://ol8_x86_64_baseos_latest`.
* **Username**, **Password** (required on create): the ULN account. Pulp never returns them;
  on edit, empty keeps them.
* **ULN server base URL**: empty = the server setting `DEFAULT_ULN_SERVER_BASE_URL`.

File Git fields (a File repository syncs the files of a Git commit; pulpcore 3.123 has it, 3.95
not):

* **URL**: the Git repository, `http://`, `https://`, `git://`, `ssh://` or `file://`. Pulp
  uses **Username** and **Password** only with `http://` and `https://`.
* **Git ref**: branch, tag or commit; empty = `HEAD`. No download policy (always immediate).

Deb fields:

* **Distributions** (required): the releases to mirror, for example `bookworm bookworm-updates`.
* **Components**, **Architectures**: space-separated; empty = all.
* **Sync source packages / udebs / installer files**: default off.
* **Ignore missing package indices**: the sync continues when an upstream `Packages` index is
  missing.
* **GPG public key**: a local file. Pulp checks the `Release` signature with it.
* **Excluded package metadata fields**: `field,...`. The sync drops these custom fields.

Container fields (a registry; the URL is `http://` or `https://`, for example
`https://quay.io`):

* **Upstream name** (required): the image path upstream, for example `podman/hello`.
* **Includes**, **Excludes**: tags or digests, comma-separated, globs such as `v1.*`; empty =
  all. pulp_container 2.27 and older has no `includes`: the form then shows `include_tags` and
  `exclude_tags`.
* **Sigstore**: the URL of a sigstore with the signatures.

Pull-through fields: the common fields, **Includes** and **Excludes**. A pull-through remote
makes Pulp pull an image from the registry on the first pull of a client (see Distributions).
The list of a Pull-through remote shows its includes.

Delete of a container or pull-through remote also lists the distributions that pull through
it: they stop pulling new images.

### Alternate Sources

`t` toggles RPM/File/Deb. An alternate content source (ACS) is another place where Pulp gets
content files, for example a near mirror. A sync of any repository then gets the files that the
ACS has from the ACS. Columns: name, paths, last refreshed, remote.

* **R** refresh: one task per path in a task group (one row in the Task Center). Refresh again
  when the source changes.
* **c** / **e** / **d** create / edit / delete, **i** full JSON.
* The remote must have the download policy `on_demand`. Create it in Remotes first.
* **Paths** (RPM and File): `path,...` that Pulp adds to the remote URL; empty = the remote URL.
  The Deb form has no paths, because pulp_deb ignores them.
* An edit that removes a path first lists the other sources that lose it: Pulp removes that path
  from every ACS that has it.
* Delete also removes the hidden repositories of the refreshes, except on Deb (see
  COMPATIBILITY.md).

### Repository Versions

From a repository (**v**), or for all repositories. Columns: number, created, present, added and
removed counts.

* **o** content. **i** full JSON.
* **P** publishes this version (always a new publication), with the publication options of **c**
  on Publications (without **Checkpoint**). **D** distributes it. The form offers
  the repository name as the distribution name, and as the base path with every character other
  than letters, digits, `-`, `_` and `.` changed to `-` (the same on Repositories and
  Publications). On Deb, both ask
  for the optional signing service; **P** also asks for the kind (`apt` or `verbatim`, see
  Publications).
* **b** points a distribution to this version (rollback, with a preview). It makes no version, so
  the distributions that follow the repository and the next sync still use the newest version. On
  Deb, the new publication keeps the signing service of the one the distribution serves now, and
  stays verbatim when that one is verbatim (**D** too, unless you pick a signing service). The
  preview says if it reuses a publication of the version or makes a new one (and why it does not
  reuse one that another user made, see Repositories). On RPM, a repository
  with a metadata signing service always gets a new publication, signed with that service: an
  older one can be unsigned. A checkpoint distribution is refused before any change (see
  Distributions). When the version is of another repository than the one the distribution
  serves now, the preview has a `WARNING:` line with both repository names (also for **b** on
  Distributions).
* **m** compares with the marked version: mark one with `Space`, then press `m` on the other. It
  lists the added and removed units (older → newer) of each content type, for example
  `+ advisory RHSA-2024:0001`. A unit with the same key but other content (a rebuilt package
  with the same NEVRA, an updated advisory) is a `~` line, counted as changed. A `warning:` line
  shows when Pulp counts other numbers. A
  `not compared (not on this server):` line names the content types that the server cannot list.
* **R** restores as latest: a new latest version with the content of this version. The preview
  shows what changes, as compare does (also `~` lines for the same key with other content), and
  what serves the new version (with autopublish, Pulp publishes it; else
  use **P**). Retention can then delete the oldest versions. On Deb, pulp_deb removes the Release
  files and indices from the new version; the next publish writes new ones. Refused for the latest
  version. When the content is the same, Pulp makes no version.
* **F** repairs: Pulp downloads missing or corrupt files again from a remote, and deletes a
  corrupt file that no remote has. **Verify checksums** (default on) reads every file, which is
  slow; off only checks that each file exists. Refused for a version without content, because
  Pulp would then repair the whole server. The notice gives the counts
  (`0 missing, 0 corrupt, 0 repaired`).
* **V** (RPM, pulp_rpm 3.39) scans the version for known vulnerabilities. Pulp asks osv.dev about
  each package, for the ecosystems in the repository's `osv_config`, for example
  `[{"name": "Rocky Linux", "releases": ["9"]}]`. Pulp refuses a repository without it: set
  **OSV config** in the repository form. The Pulp server needs access to `api.osv.dev`. The result shows the counts of the task and each package with vulnerabilities
  (`bash-5.1.8-6.el9.x86_64: RLSA-2024:1, CVE-2024-1`).
* **d** deletes the version. It names the distributions that serve the version or its
  publications, and you type the version id. Rollback never needs a delete.
* **O** prunes orphans on the whole server: content that no version has, and files that no content
  uses. Give the minimum orphan age in minutes (default 1440). The confirm counts with the same
  age, so it shows what Pulp deletes. Type the profile name. `0` also deletes the content of an
  upload that still runs. A sync downloads deleted content again.

### Content browser

Opened from a repository or a version. `t` cycles the content types of the repository type (RPM:
packages, advisories, modulemds, package groups, distribution trees and more; Deb: packages,
releases, components, indices and more). `/` searches package names or file paths.

* **i** shows all metadata of the unit (requires, provides, files, ...).
* **x** removes the marked (or selected) units: a new version of the latest version. On an older
  version, the confirm says that the units leave the latest one. The screen then shows the new
  version. The marks stay when the task fails. Older versions keep the units, but with
  **Retain versions** 1 Pulp deletes the current version, unless a distribution serves it. Then
  the confirm says so and you type the repository name: the units stay only in served versions,
  else orphan cleanup can delete them.
* **a** adds them to another repository: a new version. On Deb, it is a structured copy, only on
  the packages list.
* **c** (Deb: releases, release components, release architectures and package release
  components) creates a record in a new version of the latest version of the repository. The
  form asks for the required fields first (a release: codename, suite, distribution; then
  version, origin, label, description, and components and architectures, space or comma
  separated). A package release component lists a package of the version (name, name_version or
  name_version_arch) in one of its release components; pulp-tui reuses an existing record of
  that pair and adds it with its package and release component. From an older version, a package
  or a release component that the latest version does not have comes back into the new version:
  a confirm names it first. The confirm also names another build of the package (same name,
  version and architecture) in the latest version, which pulp_deb then removes with its records,
  and a release without an architecture of the package: a structured publication then leaves the
  package out (create the release architecture first). The screen then shows the new version. A
  structured publication serves the packages of a component in
  `dists/<distribution>/<component>/`.
* **x** and **a** send a large selection (above about 27,000 units) in batches, one task after
  the other; each batch makes a new version. The Task Center shows the task of each batch. When
  a batch fails, the batches after it are not sent. The confirm of **x** says how many versions
  it makes (on Deb, the release records of the packages count too). The result of **x** and **a**
  gives the version of each batch. With N versions, Pulp deletes the current version when **Retain
  versions** is N or less, unless a distribution serves it.

### Publications

`t` toggles RPM/File/Deb. **D** distributes exactly this publication. **i** full JSON.

* Deb lists the APT publications and the verbatim ones, newest first. The *kind* column shows
  `apt` or `verbatim`. A verbatim publication serves the files of its version as they are: the
  synced upstream `Release` files (with their signatures) and indices. pulp_deb drops these files
  from a version made by upload, copy or modify, so only a synced version gives a usable verbatim
  publication.
* **c** creates a publication (always a new one): a repository, an optional version number, and
  for Deb the **Kind** (`apt` or `verbatim`, when the server has verbatim publications) and an
  optional signing service. It also has the publication options of the server. Empty means the
  repository setting or the server default. A verbatim publication takes no signing service and
  no options. **P** in Repositories and Versions has the same fields, except **Checkpoint**
  (Pulp makes a checkpoint of the latest version only).
  * **Checksum type**, **Metadata compression**, **Repo config** (RPM): as the repository fields.
  * **Manifest file name** (File): the name of the manifest that the publication serves, for
    example `CUSTOM_MANIFEST`. Empty = the manifest name of the repository.
  * **Package layout** (RPM, Deb).
  * **Simple** / **Structured** (Deb): one component, or the upstream components (default). One of
    them must be `true`.
  * **Legacy Release files** (Deb): also the `Release` file of each component and architecture.
  * **Publish upstream Release fields**, **Excluded package metadata fields** (Deb).
  * **Checkpoint**: a checkpoint publication. Pulp then publishes the latest version, so the form
    refuses a version number. When the repository has **Retain checkpoints**, the new checkpoint
    makes Pulp clear the flag of the oldest ones: the confirm lists them, and you type the
    repository name.
* **d** deletes. It names the distributions that serve the publication (an APT or a verbatim one)
  and what each one serves after, and you type its id.

### Distributions

`t` toggles RPM/File/Deb/Container/Pull-through; a type that the server lacks is skipped (as for
Remotes). Details show **PINNED** (a publication or a version), **FOLLOWS
LATEST** (a repository) or **CHECKPOINTS** (a checkpoint distribution of a repository). The
*binding* column shows `pinned`, `latest` or `checkpoint`. **i** full JSON.

* **y** copies the content URL (OSC 52 terminal clipboard). In tmux, set
  `set -g allow-passthrough on` or `set -s set-clipboard on`. A URL with a control character
  (which the screen does not show) is not copied.
* **V** verifies what the distribution serves. One that follows a repository serves its newest
  publication, which is not the latest version when that version has no publication. A
  checkpoint distribution serves the newest checkpoint publication of its repository only at
  `<base path>/<timestamp>/` (for example `20260102T030405Z`); Verify reads it there. Deb: it
  fetches `Release`, a `Packages` index and the smallest `.deb`, and compares the digest. A
  difference reads `MISMATCH: served content differs: …`. Verify follows a redirect to object
  storage (S3, Azure, GCS), with no API credentials to that host. `NOT COMPARED: …` means that
  nothing was read to compare: a content guard refuses the API user (HTTP 401 or 403), or a File
  publication has no manifest.
* **b** re-points to a version, with a preview. It first reads that version: a number that the
  repository does not have is refused, and the message gives the latest number. On Deb, it keeps the signing service of the
  publication that it serves now, or a verbatim publication stays verbatim. On RPM, it makes a new signed publication when the repository
  has a metadata signing service. Pulp cannot pin a checkpoint distribution, so the preview
  refuses it before any change and says what it serves now. To pin it, edit the distribution,
  clear **Checkpoint**, then re-point it.
* **c** / **e** / **d** create / edit / delete. Fields: name, base path, what it serves, content
  guard, labels (Deb: the signing service of a pinned publication). Flags:
  * **Hidden**: the content app does not list it. Its URL still serves.
  * **Checkpoint**: serves the checkpoint publications at `<base path>/<timestamp>/`. Needs
    "follow repository latest".
  * **Serve config.repo** (RPM): Pulp serves a `.repo` file.

  An edit that changes what it serves (Serve = none, another repository or version), its base
  path, its content guard (set, changed or cleared) or **Checkpoint** first shows each value now
  and after (a guard by its name), and you type its name. A cleared guard makes the content
  public; a new guard gives other clients HTTP 403; with **Checkpoint** on, the base path lists
  the checkpoints and other paths need a timestamp. An edit of other fields (labels, Hidden, Serve
  config.repo) saves at once.
* A Content View distribution: you can edit its base path and its other labels. You cannot
  re-point, re-bind or rename it, or change its `pulp_tui_*` labels. Use promote or roll back.
  You cannot delete it, also not as a marked item. Unpromote the view from the environment.

**Container Distributions** (`t` after Deb) have the columns name, base path, repository and
registry path. The details show the registry path and `Pull: podman pull <registry path>`. The
form has **Serve**: `repository (latest)`, `one version` (with **Version number**; empty = the
latest version now) or `none`. Pulp does not serve one version of a push repository: the form
refuses it before any request. On edit, **Repository** is empty: empty keeps what it serves. To
change **Serve** or **Version number**, pick the repository; the form refuses the change without
it. **Private** and **Hidden** are flags. An edit that changes what it serves, its base path or
**Private** shows each value now and after, and you type its name.

The container and pull-through distribution forms have no content guard field. Pulp sets its own
content-redirect guard on these distributions and resets it on every edit, and its API refuses
another guard: pulp_container names a route for that field that does not exist (**i** shows the
guard).

A **Pull-through Distribution** (`t` again) has a remote and the columns name, base path, remote
and `in list`. `in list` counts the distributions in its list: the ones that pulls of clients
made and the ones that a user linked to it. Pull a new image through its base path and Pulp
makes a distribution for it.

pulp_container 2.30 keeps the base path of a pull-through distribution in the label
`pulp_container.pull_through` (the `base_path` field is then a UUID) and finds the distribution of
a pull by that label. pulp-tui shows the label value as the base path. Pulp does not let it
change: the edit form has no **Base path** field, and it refuses labels that drop or change that
label (Pulp takes them, and then the pulls through the distribution stop). pulp_container 2.27
and older keep the base path in `base_path`, and the form edits it.

Delete of a distribution names what Pulp deletes with it:

* A container distribution that follows a repository (not a pinned version, not none) also
  deletes the repository when it is a push repository. On a server with the push `migrate/`
  endpoint (pulp_container 2.30), it also deletes a container repository that no other
  distribution serves. The confirm names the repository.
* A pull-through distribution also deletes the distributions in its list: the ones that pulls
  made and the ones that a user linked to it, in any namespace. Their repositories stay. The
  confirm names each of them (one that you cannot see by its id). When the server does not send
  the list, the delete stops with an error before the confirm.

Type the distribution name to delete.

### Namespaces

Screen **Namespaces**: the namespaces of the registry (the first part of an image path, for
example `ns` in `ns/web`). Columns: name, created. **c** creates one (a name and labels), **d**
deletes it, **B** object roles, **i** full JSON. There is no **e**: Pulp has no `PATCH` for a
namespace, and the name is a part of every image path below it.

Delete of a namespace deletes all its distributions and its pull-through distributions, the
distributions in other namespaces that are linked to those pull-through distributions, and the
repositories that go with a distribution (see the rules above). The confirm lists each of these
with counts, a line with 0 is left out, and you type the namespace name. A linked distribution
that you cannot see is in the list too, by its id: Pulp deletes it all the same.

### Content Guards

A content guard decides who may download from the distributions that use it. The list shows
every guard of the server: name, type (`core/rbac`, `core/header`, `certguard/x509`, …) and
the distributions that use it. **i** full JSON.

* **c** asks for the type (only the types that the server has), then for its fields:
  * `core/header`: header name, header value, optional jq filter. The value is a shared
    secret: pulp-tui never shows it (Inspect, Details and Logs show `•••`).
  * `core/envvar_header`: header name and the name of an environment variable on the Pulp
    server.
  * `core/composite`: the guards of the composite. One guard that allows is enough. A
    composite without guards allows everyone.
  * `certguard/x509`, `certguard/rhsm`: the path of a local PEM file with the CA certificate.
    pulp-tui sends its content.
  * `core/rbac`, `core/content_redirect`: name and description only.
* **e** edits a guard. The header value and the CA certificate are not shown: empty keeps
  them. An edit of a field other than name and description changes at once who can download.
  When a distribution uses the guard, directly or through a composite guard (at any depth),
  the confirm lists those distributions and you type the guard name; Esc sends nothing. A
  composite that you leave with no guards gets a WARNING: anyone can then download. A new
  guard, a guard that no distribution uses and a name or description edit save at once.
* **a** (RBAC guard): download access. The form shows the users and groups that may download
  now, then allows or removes the users and groups that you pick (the role
  `core.rbaccontentguard_downloader`). The user that created the guard is in the list too.
* **d** deletes after you type the name. The impact lists the distributions that use the
  guard: Pulp removes the guard from them, so they become **public**. It also lists the
  composite guards that contain it; a composite that loses its only guard allows everyone.

### Content Views

Managed by pulp-tui, not by Pulp (see [ARCHITECTURE.md](ARCHITECTURE.md)). Columns: composite,
repositories, latest version, environments with bound versions and states. A view has no
container repositories, and no filter rule takes container content.

The *environments* column shows the version that each environment serves. A promotion that did not
complete shows after it: `Dev:v1 (v2 failed)` means that Dev still serves v1 and the promotion of
v2 failed. `Dev:- (v1 failed)` means that the first promotion into Dev failed. Promote again to
retry, or roll back to the served version to clear the failed attempt.

* **a** adds repositories: a multi-select picker of RPM, File and Deb repositories, and filter
  rules. The rules apply to each selected repository, so a mix of types needs empty rules.
* **F** edits the filter rules of one repository. **x** removes a repository; published versions
  do not change.
* **f** syncs the repositories of the view. Pick the repositories (all marked) and one policy (the
  RPM choices when the view has an RPM repository; File and Deb take any mirror policy as
  `mirror`). Each repository syncs from its default remote; one without is skipped. The result
  lists each repository: new version, no change, failed or skipped. Sync does not publish.
* **w** preview: the content that the draft selects, compared with the latest version.
* **P** publishes a new version: notes (and Deb signing) → preview → confirm. The version becomes
  active in Library. The Task Center row `publish <view>` shows the publish until its last step
  ends. When the Library step fails, the version stays published:
  `Library step failed: …; promote v4 to Library`. The Library step changes the Library
  distributions of repositories that the new version does not have, as **M** does; the preview
  names each one under `In Library:`. It also names there each repository that the Library step
  fails for, with the same reason and way out as the **M** preview.
* **P** refuses a view that holds a snapshot repository. Remove it (**x**) and add its source. To
  use the content of another view, make a composite.
* The preview names each repository as the view records it. When Pulp has another name for it
  (it was renamed, or its row was changed in the shared database), the line says
  `os (Pulp repository <name>)`: that repository is what the publish copies. When the
  repositories of the view change after the preview, **P** stops before it makes anything: press
  **P** again to see the new preview.
* **v** versions. **i** full JSON.
* **M** promotes a version to an environment, with a preview of every distribution. The preview
  reads the distributions from Pulp and does the checks of the promotion. When the distribution of
  the pulp-tui name lost the labels of the view, belongs to another database or is a checkpoint
  distribution, the preview says that the promotion fails for that repository, and how to fix it
  (for example: restore the labels or delete the distribution, then try again). A distribution of
  the view that was renamed outside pulp-tui
  shows with its real name. The promotion looks for the pulp-tui name. When the renamed one still
  has the pulp-tui path, the promotion fails for it. When it has another path, the promotion makes
  a new distribution at the pulp-tui path, and the renamed one keeps its publication, but pulp-tui
  no longer records it (drift check and unpromote do not see it). In both cases, rename it back
  first. A new distribution needs a free path that is not above or below the base path of another
  distribution (Pulp refuses overlapping base paths): the preview names a distribution that has
  the path or overlaps it, and the promotion then fails for that repository, before Pulp is
  asked. A repository that the version does not have stops serving; the preview names it, also
  when its distribution serves content that was set outside pulp-tui (a publication, a repository
  or a repository version; the drift check reports it too). When its distribution
  was deleted outside pulp-tui, the promotion sends nothing for it and forgets it; the preview
  says so. Pulp hides a distribution that your user may not view (404), as if it were deleted.
  So when your Pulp user is not an administrator and pulp-tui records a publication there, it
  keeps the row and the promotion fails for it: run it again as a Pulp administrator, or get
  the view permission. When its distribution no longer has the labels of the view (someone took
  it over), the promotion does not change it and forgets it too; the preview says so. When it
  still serves a publication of the view, a version delete keeps that publication and its
  snapshot.
* **b** rolls an environment back. After Library: only a version older than the newest bound one
  (served or attempted), or that one again (a retry). For a newer version, or an environment
  without a version, use Promote. In Library: any published version.
* **u** unpromotes: it deletes the distributions of the view in the environment (the dialog lists
  the paths; type the view name) and removes the binding, so you can delete the version. Versions
  and snapshots stay. Refused while a later environment on the path has the view: go back along
  the path (Prod, then Test, then Dev).
* **D** verifies all environments (drift check). `OK` means: each distribution serves the
  publication of the snapshot, and the served metadata (`repomd.xml`, `Release`, the File
  manifest) match it; for RPM and Deb also the smallest package with its digest. Other files are
  not downloaded. A File publication without a manifest, or a distribution whose content guard
  refuses the API user, has nothing to compare: the `OK` line says `not compared` and names the
  repository with the reason. While a workflow holds the lock of the
  view (for example a promotion that runs), an environment with drift gets one line that names
  that workflow: verify again when it ends. Otherwise it names one action per kind of drift:
  * a distribution that serves another publication (also one of a repository that the version
    does not have), is gone, or a promotion that did not complete: promote the bound version
    again, or, when the prior environment no longer has that version active (Promote refuses
    it), roll back to it (**b**);
  * a snapshot or publication that is gone or another one: publish a new version and promote it
    (a promotion of the same version cannot bring it back);
  * served files that differ: check the content app, then **Repair** the snapshot version;
  * no `base_url`: set `CONTENT_ORIGIN` on the Pulp server;
  * `retain_repo_versions` on a snapshot repository: clear it with the Pulp API or CLI.
* **U** breaks the lock of the view. It shows the holder; type the view name. See "Locks".
* **c** creates. **e** edits the description (composite: also auto publish and the pins).
* **d** deletes the distributions and snapshot repositories of the view, never the source
  repositories. The dialog lists every served path. A composite loses only its distributions.
* For **d** and **u**, also type a served protected environment after the view name, for example
  `web Prod`.

**Served paths.** A promoted repository serves at
`https://<pulp>/pulp/content/<label>/<view>/<repo>/` (`<label>`: see "Lifecycle Environments"). A
promotion keeps the path of an existing distribution, so you can change a base path in
Distributions. A relabel moves all paths of the environment to `<label>/<view>/<repo>`, also the
changed ones.

#### Filters

Rules separated by `;`:

```
include name=kernel* arch=x86_64 evr>=5.14-1
exclude name=*-debuginfo
include name=nginx* arch=amd64 version>=1.22    # Deb repositories
exclude name=*-dbg version<1.0                  # Deb repositories
exclude path=isos/*            # File repositories
```

* A unit is selected when (no include rule exists or one matches) and no exclude rule matches.
  All criteria of one rule must match.
* RPM: `name=`, `arch=`, `evr`. Deb: `name=`, `arch=`, `version`. File: `path=`. A criterion of
  another type is refused.
* `evr` and `version` take `= < <= > >=` with RPM or Debian version comparison. `epoch:` is
  optional. Without a release (RPM) or revision (Deb), the rule compares only epoch and version.
* The value must start with a letter or digit, so a typo such as `evr=>5.14` is refused.
* A value with a control character is refused. `import-cv` takes only rules that this form takes.
  A stored rule that the form refuses (for example one edited in the database) stops the publish
  and the preview with an error, for example
  `invalid filter rules of baseos: rule "include name=[ name=x" changes when it is read back (a space in a value?)`.

#### Deb repositories in Content Views

A view can hold Deb repositories, also with RPM and File repositories (then without filter rules).
Publish uses a structured copy (the server needs the Deb copy API), so apt finds the same
distributions and components. A filtered snapshot has only the selected binary packages, and the
publication makes new indices.

The Publish form has one **Deb signing** choice for all Deb repositories of the view:

* `same as source` (default): the snapshot gets the signing service and the per-release keys of
  its source.
* `none`: no keys. Clients get an unsigned `Release`.
* `service`: the snapshot gets the picked **Signing service** and no per-release keys.

pulp-tui changes only the snapshot repository, never the source. The version stores the choice,
so *Resume* signs the same way. When Pulp refuses the service, delete the version and publish again
with another choice. Each Deb repository gets a new publication in each version. A composite
publish does not ask.

**Large selections** (above about 35,000 packages) go in batches (see COMPATIBILITY.md). The
progress shows each step, for example `main: copying 25316 units (2/3)`. When a publish stops
between batches, *Resume* continues it.

#### Composite Content Views

A composite view joins other Content Views (its **components**). Example: `rocky9` has
`rocky9-os` pinned to a tested `v1`, and `rocky9-extras` on `latest`.

* **Create**: `c` with *Composite (fixed after create)*. A composite has no repositories or
  filters of its own, and cannot be a component (no nesting). `F`, `f` and the repository forms of
  `a` and `x` are not available.
* **Components**: `a` picks normal views and asks for the pin of each: `latest` or one published
  version (`v3`). `x` removes one. `e` changes the pins and **auto publish**. Changes take effect
  at the next publish.
* **Repository rule**: two components must not hold the same repository, and two repositories must
  not give the same path segment (`os/x` and `os x` both give `os-x`). pulp-tui checks this on add
  and at each publish.
* **Publish** uses the newest published version for `latest`, and copies nothing in Pulp: the
  composite version points at the snapshots and publications of the components. It is refused,
  before it writes anything, with no components, a `latest` component without a published
  version, a pinned version that is not published, or a repository clash. The preview lists each
  component version (`rocky9-extras: v1 -> v2`), then the content changes.
* **Served paths**: the composite has its own distributions at `<label>/<composite>/<repo>`.
  Promote, roll back and drift check work as for a normal view.
* **Auto publish** (default off): when a component on `latest` publishes, the composite publishes
  too, under its own lock. The notice gives the result. A failed composite gives a warning; the
  component stays published. Auto publish never promotes, and publishes nothing while Library is
  protected. When the client stopped before the auto publish (quit, crash, Connect), press **R**
  on the newest component version: it publishes each composite that does not have it yet.
* **Delete**: you cannot delete a component view, or a component version that a composite version
  uses or a composite pins. The error names the users. A composite delete removes only its own
  records and distributions.

### Content View versions

* **M** promote. **b** roll back. **m** compare with the marked version (composites: component
  versions first, then the content changes).
* **R** resumes a failed or interrupted publish. It continues from the checkpoints and attaches to
  a submitted task, also for a publish that another operator started. The version becomes active
  in Library only when no newer version is published. For a published version with an
  `interrupted` Library step, it runs the Library step and auto publish again. For the newest
  published version, it runs the auto publish of each composite that does not have it yet. Auto
  publish does not run while Library is protected: when only that is left, **R** refuses and names
  the composites to publish yourself. **R** always asks first (with a protected Library, you type
  `Library`). The confirmation names what each repository that is not published yet copies from:
  its source version, the Pulp name of the repository as the **P** preview gives it, and the Deb
  signing. When its Library step changes Library distributions (as **P** does), it also names each
  change under `In Library:`. When the sources change after the confirmation, **R** stops: press
  **R** again.
  **R** refuses a version whose row names a source version of another repository, a signing that
  is not a signing service, or a snapshot version of another repository (a change in the shared
  database): delete the version and publish again.
* **W** watches the task of the copy step or the publication step. Other steps show their tasks
  only in the session that runs the publish.
* The *environments* column names each environment that serves the version, and an attempted
  promotion that did not complete with its state, for example `Dev (failed)`.
  `Dev (served in part)`: a promotion of the version was `partial`, then a later one did not
  complete, so some repositories in Dev still serve this version.
* **d** deletes. Refused while an environment serves the version (also in part), while a promotion
  of it did not complete (`bound to Dev (failed)`, as the *environments* column says), or while a
  composite uses it. The confirm lists each publication and snapshot version that it deletes, and
  each one that it keeps (still served by an environment) with the reason. Version 0 of a
  snapshot repository is always kept: each unfiltered RPM or Deb copy starts on it. An object that
  is not part of the version's snapshot repository (its row was changed in the shared database) is
  kept too. When this list changes after the confirm, the delete stops before Pulp is asked:
  press **d** again to see the new list.
* **i** details: source versions, snapshot versions, publications, unit counts, component
  versions.

A `publishing` version, or a `promoting` promotion, shows as `interrupted` when nobody holds a live
lock on the view (the client quit, crashed or ran Connect). Press **R** for a version. Promote or
roll back again for a promotion.

### Lifecycle Environments

Library exists by default. With a shared database, all operators see the same environments. The
*bound views* column shows the served version of each view and a promotion that did not complete,
for example `web:v1 (v2 partial)`.

* **c** creates an environment after an existing one. Paths can branch.
* **L** toggles protection. To change what a protected environment serves, you type its name
  (promote, roll back; for Library also publish and *Resume*). To remove protection, you also
  type its name (with a shared database, it applies to all operators). Adding it asks nothing.
* **d** deletes an unused environment. First it shows why it is refused (bound views, later
  environments), or the served rows that pulp-tui forgets (their distributions stay in Pulp).
  Then you type the environment name.
* **e** edits the **label**, the part of the served path that names the environment. A new
  environment gets its name in lower case (`Dev` gives `dev`). A label has 1-64 characters of
  `a-z 0-9 - _ .` and is unique on the server. No other distribution may have the label, or a
  path below it (`<label>/…`), as its base path: the paths below a label belong to its
  environment, and Pulp refuses overlapping base paths, so a later promotion could fail there.
  The edit refuses such a label and names the distribution, before it changes anything. A new
  environment gets no such check; a promotion that overlaps fails on that repository only, and
  its preview says so.
* The relabel shows the paths that move (`/old -> /new`), and you type the environment name. Then
  it moves each distribution in place (one task each), and shows the result and the drift check of
  each bound view. It locks every view bound in the environment. A row that fails stays at its old
  path: run **e** again with the same label.

### Replication

Native Upstream Pulp objects (tech preview). Pulp replicates container distributions too. The
fallback (**F**) does not: it takes RPM, File and Deb.

* **R** replicates now and shows the task group result.
* **H** shows the 5 newest replication task groups of this upstream.
* **c** / **e** / **d** create / edit / delete, **i** full JSON. Fields:
  * upstream base URL (as *this* Pulp server reaches it), API root (`pulp/`), domain,
    credentials, CA and client certificates, TLS validation. Edit never shows them: empty
    keeps the stored value, and **Clear …** (shown for each stored one) removes it;
  * distribution filter (`q_select`, for example `name__startswith="rhel9"`);
  * deletion policy: `nodelete` (default), `labeled` or `all`; every policy but `nodelete`
    may delete local objects and needs a typed confirmation when you set it, and on Replicate;
* **d** shows how many repositories, remotes and distributions its replications labelled
  (they stay) and its waiting or running tasks, then asks for the name.
  * **Replica download policy** (`immediate`, `on_demand` or `streamed`), concurrency, max
    retries, timeouts. Pulp copies them to the replica remotes.
* **F** fallback: sync from another profile. Choose types (RPM and File, RPM, File, or Deb), a name
  filter, and additive or mirror mode. A dry run lists `CREATE` / `SYNC` / `SKIP` per distribution
  before anything changes. You can run it again safely.
  * Both servers need the plugin of each type.
  * A File or Deb distribution without a readable publication is a `SKIP` row with the reason;
    so is a File one without a manifest.
  * A Deb replica syncs the releases (`dists/`) that the upstream publication serves and publishes
    them in the same mode: structured, simple or verbatim. A verbatim publication of a flat
    repository serves it at the root, and the replica syncs it from there. A verbatim publication
    of a version that no sync made has no Release file: its row is `SKIP`. It is signed only when its repository
    has a signing service; the dry run row says when the upstream is signed and the replica will
    not be. Set the service before the first run: a rerun reuses the publication of an unchanged
    version.
  * A checkpoint distribution serves its checkpoints at `<base path>/<timestamp>/` only. The
    replica syncs the newest checkpoint at the time of the run (the row names its timestamp); a
    later run moves the replica to the checkpoint that is newest then. An upstream checkpoint
    distribution without a checkpoint publication is a `SKIP` row.
  * The dry run does the distribution checks of the run. A local distribution with the base path,
    or a base path above or below it (Pulp refuses overlapping base paths), makes the row a
    conflict (`SKIP`), before anything is created.
  * A labeled replica remote, repository or distribution that another Pulp user (or a group) has a
    role on is a conflict too: `... exists, but this database does not record it and user eve has
    role ... on it`. This includes a replica that another operator made: that operator runs it
    again, or removes the role.
  * So is one with a field that the replication does not set: a proxy, `tls_validation` off, a CA
    or client certificate, headers, a user name or password, a Deb `gpgkey`, a content guard, a
    retention, autopublish or package signing. pulp-tui records no replica, so it cannot tell
    such a replica from one that another user made. **If you change one of these fields by hand
    on a replica remote or repository, the next rerun stops with a 409 that names the field**
    (`... its field differs from a new one (proxy_url is "...", not null)`): set it back, or
    delete the replica (the next run makes it again). The run does not reset the field for you.
    A signing service on the replica repository is allowed (see above).
  * It does not follow an upstream base path change: the dry run row is a conflict
    (`... serves <old> instead of <new>`). Delete or move the replica distribution by hand.

### Exporters

Disconnected export with the exporters of pulpcore. Pulp writes the files to a directory on its
own disk, which must be in the server's `ALLOWED_EXPORT_PATHS` (empty by default). `t` toggles
Pulp and filesystem exporters. **i** full JSON. The repository pickers also list Content View
snapshots, marked `(snapshot of Content View <view>)`: export a published version that way.

Pulp exporters:

* **c** / **e**: name, directory, and RPM, File, Deb and container repositories.
* **E** exports. The form shows each repository with its latest version and its version in the
  last export. The export is one file, or chunks of a maximum size (`1GB`). Default: a full export
  of the latest versions.
  * **Incremental**: only the content added since the last export. Import it on a server that has
    the earlier exports.
  * **Start versions** (`web=3,os=7`, incremental only): start from these versions. The form
    refuses an incremental export of a repository without a start version.
  * **Versions** (`web=3,os=7`): export these versions; the others get their latest version.
  * At the end, pulp-tui shows the TOC file (`<directory>/export-<id>-<time>-toc.json`) and the
    output files. Copy them to the disconnected server and import the TOC there.
  * There is no dry run: pulpcore 3.123.1 accepts `dry_run` but writes the export all the same.
* **o** lists the exports (time, repository versions, TOC). **d** on an export deletes its record.
* **d** on an exporter shows its number of exports; type its name. The export files stay on the
  server disk.

Filesystem exporters write the plain files of one publication or version (RPM, File and Deb; a
container repository has no publication, so the **E** picker does not list it and **E** refuses a
typed one):

* **c** / **e**: name, directory, method (`write`, `hardlink` or `symlink`).
* **E**: a repository, a version (empty = latest), and a publication of that version or the
  version. The publication is the newest one of the version that only your Pulp user has a role
  on (Deb verbatim ones too), as it is: its mode and signing service stay. A confirm names it and
  its settings before anything is written, and names a newer publication that another user made
  (a publication creator with view permission on the repository can make one), which is
  skipped. **E** never makes a publication: without one of yours it refuses (`... has no
  publication made by you: publish it first`). **Start version number** (optional, same
  repository): Pulp writes only the files that this version does not have (a publication: and
  all its metadata files), for example the changes since the version of the previous export.
* The directory must not exist. Change it before the next export.

### Importers

Disconnected import of a Pulp export. Copy the export files to a directory in the server's
`ALLOWED_IMPORT_PATHS` (empty by default). Pulp must be able to write there.

* **c** / **e**: name and mapping `source=destination,...` (an exported repository name, then a
  repository of this server). Each destination must exist and must not be a Content View
  snapshot; pulp-tui checks it first. An unmapped repository goes to the repository of the same
  name, or Pulp skips it.
* **I** imports: type the path of the `-toc.json` file on the server, or of the `.tar` of an
  export without chunks (for example one that came without its TOC). pulp-tui first runs the
  import check and shows its result. When the check fails, nothing is imported. Each imported
  repository gets a new version with exactly the exported content. Older versions stay, but a
  destination with **Retain versions** N then keeps only the versions that a distribution serves
  and the newest N others: Pulp deletes the rest, with their publications. When Pulp finds no
  destination repository, pulp-tui gives a warning.
* A mapping (also one set outside pulp-tui) to a Content View snapshot is refused. Pulp does not
  tell before the import which repositories the export has, so pulp-tui cannot refuse an
  unmapped repository with the name of a snapshot. The confirmation then names every snapshot
  of this server that such a repository would change, and you type the importer name. To keep a
  snapshot unchanged, map that repository to another destination first.
* **o** lists the imports (time, TOC, task). **i** full JSON.
* **d** shows the number of imports; type the importer name. The imported versions stay.

### Users, Groups, Roles

* **Users**: **R** roles, **c** / **e** / **d**, **w** set password (local Pulp users only),
  **A** enable/disable. Delete refuses your own user and warns for staff. When the server does not
  name the user of the session (bearer or certificate auth without `login/`), the delete confirm
  says that it cannot tell whether this is your own user. A new password for your
  own user asks you to type the user name: with Basic auth, the session then gets 401 until you
  update the profile's secret and Connect again.
* **Groups**: **o** members (**c** add a user, **d** remove), **R** roles, **c** create, **e**
  rename (members and roles stay), **d** delete.
* Delete reads the impact first, then you type the name: for a user, its groups and its role
  assignments; for a group, its members and its role assignments; for a role, the users and groups
  that have it (pulp-tui reads the roles of each user and group, because the lists have no role
  filter).
* **Roles** of a user or group: **c** adds a role, an optional object, or an optional domain (when
  the server has domains; not both, Pulp refuses that). **d** removes. Owner and admin roles ask
  to confirm.
* **Roles** screen: system roles are read-only. **c** / **e** / **d** a custom role (permissions as
  a comma list).

### Domains

Only on a server with `DOMAIN_ENABLED` (status `domain_enabled: true`); else the screen says
that the server does not support it. Each domain has its own repositories, content, artifacts
and storage. The list shows name, storage class and description. Pulp does not edit, delete or
migrate the `default` domain; pulp-tui says so before it sends anything.

* **c** creates a domain: name (it becomes part of the URLs: `/pulp/<name>/api/v3/`),
  description, storage class (the classes of the server) and storage settings, a JSON object
  such as `{"location": "/var/lib/pulp/media"}` (FileSystem) or
  `{"bucket_name": "b", "access_key": "…", "secret_key": "…"}` (S3). The settings field is
  never shown, because it can hold keys. Two switches: redirect downloads to the object storage,
  and hide the distributions that have a content guard.
* **e** changes the description and the two switches. The storage changes only with **M**; a
  domain is not renamed (every URL of the domain would move).
* **d** counts what you may see in the domain (repositories, remotes, distributions, content
  units, artifacts; `?` when you may not list them), then you type the name. Pulp refuses while a
  repository version holds content, or while a repository, remote, distribution or other object
  is in the domain; the task then fails with Pulp's reason, and nothing is deleted. Else Pulp
  deletes the orphan content and the artifacts of the domain (with their files) and its task
  records.
* **M** migrates the storage: the new class and its settings, then you type the name. Pulp copies
  every artifact to the new storage and then uses it. Until the task ends, the other tasks of the
  domain wait. Pulp does not delete the files in the old storage.

### Access Policies

The access policy of each API viewset: viewset name (`repositories/rpm/rpm`, `tasks`, …),
customized (an operator changed it) and the number of statements. `/` searches the viewset name.
**i** shows the statements, creation hooks and queryset scoping.

pulp-tui does not edit a policy: a wrong statement can lock users out, and a form line is no
place for a JSON policy. Use the Pulp CLI or the API for that.

* **R** resets a customized policy to the default of its plugin. The confirmation shows the
  statements that are lost; you type the viewset name. Users may get or lose access at once.
  On a policy that is not customized, pulp-tui says so and sends nothing.

### Tasks

The Task Center shows tracked tasks: label (the operation that started it), state, progress (only
what Pulp reports), start time and error. The top box lists the running client operations. A
native replication or an ACS refresh is one row for its task group. `t` cycles: tracked tasks →
server tasks → task groups → workers.

* A Content View publish or resume is one more row at the top: `publish web` or `resume web v3`.
  It stays `running`, with the current step as progress, until every step ends: the repositories,
  the Library step and the auto publish of composites. Its Pulp tasks are the rows below it, and
  each one completes by itself. Then the row shows `completed` (the new version is active in
  Library) with the result notice, `warning` when the version is published but not all of it was
  done (the Library step failed or did not change Library, or an auto publish failed; the notice
  says what to do), `failed` with the error, or `stopped` when the client stopped waiting (Pulp
  tasks continue; **R** on the version resumes it). This row is not a Pulp task: **W** and **X** do
  not apply, and it does not come back after a restart.

* **W** live view of the task. **i** details with all progress reports.
* **X** cancels on the server. On a task group, it cancels the whole group; the confirm counts its
  unfinished tasks.
* **z** dismisses finished tasks, also from the local file: they do not come back after a restart
  or a Connect. Pulp keeps its task records. Above 500 tracked tasks, the oldest finished one goes
  by itself.
* At start and at Connect, the Task Center attaches every unfinished task again, and shows the 50
  newest finished ones.
* A canceled or skipped task gives a warning; a failed task gives an error.
* A task that the server does not have (404) shows `gone`. When polls get 401 (the credentials of
  the session no longer work, for example after you changed your own password), the tasks show
  `unauthorized`, polling stops, and one error tells you. Fix the profile's secret and Connect
  again: the tasks are attached again.

Server tasks:

* **a** tracks the task. **W** tracks it and opens the live view. A task that the Task Center
  has already keeps its row: its label and a final state stay.
* **F** filters on the server: state, name contains, resource href (the tasks that locked an
  object), started at or after (`2026-11-01` or `2026-11-01T08:00:00Z`). The title shows the
  filters.
* **d** deletes the record of a finished task (what the task made stays); type its id. Cancel an
  unfinished task first.
* **P** purges finished tasks of the whole server: *Finished before* (`2026-10-01`) and states
  (`completed`, `failed`, `canceled`, `skipped`; default `completed`). pulp-tui counts the tasks
  first, then you type the profile name.

**Task groups** (newest first, no search): counts of tasks by state. **i** shows the tasks, **X**
cancels the group. **a** tracks the group as one Task Center row, **W** also opens the live view.
**Workers** (read-only): name, last heartbeat, current task.

### Task Schedules

The tasks that Pulp starts by itself, read-only: name, task, interval (`1 00:00:00` is one
day), next dispatch and last task. `/` searches the name. **W** tracks the last task in the
Task Center and opens its live view. **i** full JSON.

### Uploads

Chunked uploads that are not committed, oldest first: id, created, size (in bytes, as the
client declared it) and completed. Pulp deletes an upload when it is committed. pulp-tui
deletes its own failed upload; the uploads of other clients, or of a pulp-tui that stopped,
stay until you delete them. **i** shows the chunks.

* **d** deletes the selected upload, or the marked ones (`Space` marks). It asks for a plain
  confirmation, not a typed name: an upload holds only the chunks that a client sent, and no
  content, artifact or repository changes. A client that still sends that upload fails and
  must start again. An upload whose delete fails stays marked.

### Artifacts

The files that Pulp stores, newest first: created, size (bytes) and sha256. Pulp's default
policy lets only an administrator list them. `/` finds one artifact by its full sha256 (the API
has no partial match). **i** full JSON, with the other digests and the storage path.

There is no delete: Pulp marks the artifact delete as deprecated, and its default policy refuses
it. *Prune orphan content* (**O** on Repository Versions) deletes the artifacts that no content
uses.

**F** repairs the files of all content of the server (of the profile's domain), also with an
empty list. *Verify checksums* is off by default: Pulp then checks only that each file exists;
on, it reads every file and compares its digest (slow on a big server). pulp-tui counts the
content, then you type the profile name. Pulp downloads a missing or corrupt file again from a
remote that has it, and deletes a corrupt file that no remote can give again. The Task Center
shows the task; at the end pulp-tui reports the missing, corrupt and repaired counts.

### Logs

All events of this session, newest first, with UTC times. It works without a connection.

* `request`: each HTTP request (method, path, status or error, duration).
* `action`: each action that you started, also a cancelled one.
* `notice`: each footer message with its tag.

`Enter` opens a row (a request shows the full bodies). `/` filters. `t` shows or hides task polling
(hidden by default).

The log never records the `Authorization` header. It shows as `•••` the JSON values of
`password`, `token`, `secret`, `client_key`, `authorization`, `headers`, `header_value`, `access_key`,
`secret_key`, `account_key`, `cloudfront_key`, and of keys that end in `_password`, `_token` or `_secret`,
in any letter case. An upload shows only its size. A body is
cut at 64 KiB. The log keeps 1000 rows in memory only and is gone when you quit.

The user info of each URL shows as `•••` (`http://•••@host/`): in Logs (also in a body that is
not JSON), Inspect and Details, in text views, in notices and error texts, in the progress text of
a running operation, in picker load errors, in task errors (Task Center and Inspect), in the log
file and in the errors of the command line.

## Server profiles

The config file is `--config`, `$PULP_TUI_CONFIG`, or `$XDG_CONFIG_HOME/pulp-tui/config.toml`.
`pulp-tui config-example` prints a full example. The profile is the first of: `--profile`,
`$PULP_TUI_PROFILE`, `default_profile`, the first profile.

When the TUI saves the config (a profile, hidden screens), it changes only the keys whose values
changed. Comments, order and layout stay. A removed key goes with the comments above it; the
comments above a removed profile stay. A file that is not valid TOML is not changed (error).

Secrets are references:

| Reference                | Use                                                     |
| ------------------------ | ------------------------------------------------------- |
| `env:PULP_PASSWORD`      | environment variable                                    |
| `file:/run/secrets/pulp` | secret file (the last newline is removed)               |
| `keyring`                | system keyring, service `pulp-tui`, user = profile name |

* `auth`: `basic` (username and secret), `bearer` (the secret is the token), `none` (anonymous, or
  the identity of the mTLS client certificate).
* `ca_cert` (PEM bundle added to the system roots), `client_cert` and `client_key` (mTLS).
* `proxy`, `timeout_secs`, `read_only`, `production`.
* Never put credentials in `url`. `proxy` must not hold a password; set an authenticated proxy in
  `HTTPS_PROXY`.

### System keyring

pulp-tui stores secrets in the keyring of the operating system: Secret Service over D-Bus on Linux
and BSD (GNOME Keyring, KDE Wallet, KeePassXC), Keychain on macOS, Credential Manager on Windows.

| Secret                        | Keyring user      |
| ----------------------------- | ----------------- |
| Pulp server of profile `prod` | `prod`            |
| `[profiles.prod.database]`    | `[database]:prod` |
| top-level `[database]`        | `[database]`      |

* **K** on Servers only writes the keyring. Also set `secret = "keyring"` in the config. **K**
  again replaces the secret.
* **K** on a profile that uses the top-level `[database]` stores its secret (user `[database]`).
* On Linux the entry goes to the `default` collection (it can ask to unlock).
* Builds without the `keyring` feature (the container image) give an error for `keyring`. Use
  `env:` or `file:`.
* KDE Plasma 6: KWalletManager does not show these entries, but they are there (folder
  `Secret Service`). Use `secret-tool`.

```sh
secret-tool search --all service pulp-tui          # list entries (prints the secrets)
secret-tool store --label='keyring:[database]@pulp-tui' service pulp-tui username '[database]'
secret-tool clear service pulp-tui username prod   # remove the secret of profile prod
```

## Content View database

Content Views, environments and their history are in a database. By default this is the local
SQLite file `<data-dir>/pulp-tui.db`, for one operator. Several operators can share one database.
Each pulp-tui connects to it directly; press `r` to see the changes of another operator.

```toml
[database]                       # default for all profiles
url = "postgres://pulp_tui@db.example.com:5432/pulp_tui"   # or "sqlite:///srv/pulp-tui/cv.db"
secret = "env:PULP_TUI_DB_PASSWORD"                         # env:VAR, file:/path or keyring
ca_cert = "/etc/pki/tls/certs/internal-ca.pem"              # optional, PostgreSQL only

[profiles.prod.database]         # this profile only
url = "postgres://pulp_tui@db.example.com:5432/pulp_tui_prod"
secret = "keyring"               # keyring user [database]:prod
```

The database of a profile is the first of these (TUI and command line): its
`[profiles.<name>.database]` (`url = "local"` there means the local file), the top-level
`[database]`, the local file.

* A URL with a password is refused. Error messages show the URL without the password.
* PostgreSQL traffic is always encrypted and verified (`verify-full` replaces any `sslmode` of the
  URL), except over a Unix socket or to `localhost`, `127.0.0.1` or `::1`. The server certificate
  must list the host name or IP address of the URL.
* `ca_cert` is added to the roots built into pulp-tui. The system trust store is **not** used for
  the database, so an internal CA always needs `ca_cert`.
* When the database cannot open, the Pulp screens still work, and the Content View screens show
  `shared database unavailable: <reason>`. pulp-tui does not use the local file instead. Fix the
  cause and Connect again.
* Profiles with the same URL share one open database.

### Migrate

The local file migrates when it opens. An external database changes only with
`pulp-tui db migrate`, or with the question on Connect. Without a current schema, the Content View
screens show `database not migrated (...)`, and the Content View commands stop.

* **Connect** asks `Migrate database of <profile>?` with the schema change (for example
  `empty -> 5`). Enter migrates; Esc does not. A save with a new database asks the same.
* The role of the connection must be able to create tables.
* After a migration, all operators need this pulp-tui version or newer. An older one stops with
  `database schema N is newer than this pulp-tui`.
* Only the migration creates a SQLite file.
* A read-only profile gets a warning instead: run `pulp-tui db migrate --profile <name>`.

### Change the database of a profile

When you edit the database URL of a profile, pulp-tui counts the Content View data of this server
in the old database. With no data, it saves at once. Else it asks `Database of <profile> changes`:

* **copy and switch**: copy the data as `db copy` does, then save the profile;
* **switch without copy**: save only; the old data stays in the old database;
* **Esc**: change nothing.

A read-only profile, or an old database that cannot be read, gets only **switch without copy**. A
change of only the secret or the CA saves at once. The change takes effect at the next Connect.

### Set up a shared database (administrator)

1. Create the PostgreSQL database and a role for the operators.
2. Run `pulp-tui db migrate --profile <name>` with a role that can create tables. Do this again
   after each pulp-tui upgrade.
3. Give the operator role only `SELECT`, `INSERT`, `UPDATE` and `DELETE`. Grant again after a
   migration that adds tables, or use `ALTER DEFAULT PRIVILEGES`.

   ```sql
   GRANT USAGE ON SCHEMA public TO pulp_tui_op;
   GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO pulp_tui_op;
   ```

4. Each operator puts the same `[database]` (or the same profile `database`) in the config.

### Copy the data (`db copy`)

`pulp-tui --profile lab db copy` copies the Content View data from the local file into the
database of `lab`. `--from <profile>` reads the database of another profile instead (default:
`local`).

* It copies views (with repositories, filters, components, pins, auto publish), versions and
  checkpoints, environments, bindings and the audit log. It does not copy task references,
  replication history or locks.
* The rows get new IDs. The copy is one transaction. The source does not change.
* It never merges: when the target has a view, or an environment other than Library, with the same
  name for this server, it stops and writes nothing.
* It refuses when the source and the target are the same database, and when a source view has a
  live lock (renewed in the last 2 minutes).
* A read-only profile cannot run it. Run it once for each server.
* After the copy, the objects in Pulp get the database ID of the target at their next publish or
  promotion. The old source then cannot change them.

### What is shared

| In the shared database                                        | Always local           |
| ------------------------------------------------------------- | ---------------------- |
| views, filters, versions, checkpoints, environments, bindings | Task Center references |
| audit log (with the operator), locks                          | replication history    |

* **Server key.** Shared rows belong to a server, not to a profile name. The key is the URL, API
  root and domain, for example `https://pulp.example.com/pulp/#default`. **All operators must use
  the same scheme, host name, port, `api_root` and domain.** A short host name, an IP address or
  `http://` gives another key (a default port does not). The Dashboard shows
  `shared database scope: <key>`; compare it between operators.
* **Operator.** Locks and audit rows name `username@host`, for example `alice@ws12`. In a
  container, use `--hostname` so that the name stays the same.
* **Read-only profiles.** With a shared database, a read-only profile also cannot change Content
  View definitions (create, edit, add or remove repositories, filters and components) or
  environments, cannot run `import-cv` or `db copy`, and gets no migration or "copy and switch".
  With the local file these actions stay. The label edit on Lifecycle Environments moves
  distributions, so it is always blocked.

### Locks

* Publish, *Resume*, promote, roll back, unpromote and delete (a view or a version) lock **one
  Content View**. A second operator, or a second pulp-tui on the same file, gets
  `Content View web is locked by alice@ws12 (promote to Prod) since 14:02 UTC` before anything goes
  to Pulp.
* A composite publish locks only the composite. Auto publish locks each composite after the
  component lock is released.
* A relabel locks **all** views bound in the environment. When another operator holds one, it stops
  before any change.
* Preview, compare, drift check and sync do not lock. Definition edits do not lock: the last write
  wins.
* The holder renews the lock every 30 s. A lock not renewed for 2 minutes expires, and the next
  operator takes it. After a crash, the lock stays until it expires.
* A workflow that loses its lock stops before its next change: `lock on web lost: <reason>`. It
  also stops when its own lock was not renewed for 90 s (for example after sleep). A stopped
  publish continues with *Resume*. A stopped promotion is `partial` or `failed` and the
  environment keeps its served version: promote again, or roll back.
* **Break lock** (**U** on Content Views) removes the lock that the dialog shows. Use it only when
  the session of the holder is dead. Its workflow stops within 30 s. The audit log records it.

### Database ID

Each Content View database has a random ID. Snapshot repositories and Content View distributions
carry it as the label `pulp_tui_db=<id>`.

* pulp-tui refuses to change an object with the ID of another database:
  `... is owned by another pulp-tui database (<id>)`.
* It also refuses an object without the labels of its view and environment:
  `... is not labeled pulp_tui_env=Dev`. Delete and unpromote keep such an object.
* Labels do not prove that pulp-tui made an object: any user who may create it may set them,
  also a copied ID. When publish or promote finds a snapshot repository or distribution by its
  name, and the database does not record it, pulp-tui uses it only when it is as pulp-tui makes
  it: no one but your Pulp user has a role on it (Pulp gives the creator the owner role), and its
  guarded fields are those of a new one (no content guard, default remote, retention,
  autopublish or package signing). An object that pulp-tui made before a crash passes. Otherwise
  the step and its preview refuse it:
  `distribution ... exists, but this database does not record it and user eve has role rpm.rpmdistribution_owner on it: delete it, or remove that role, then try again`,
  or `... and its field differs from a new one (content_guard is "...", not null): delete it, or set it back, then try again`.
  A group role is refused too, and so are roles that your user cannot read.
* Such an unrecorded distribution must also be at the path that pulp-tui gives a new one
  (`<env label>/<view>/<repo>`): its maker may have chosen another path, for example a Prod path
  for Dev content. Promote and its preview refuse it there:
  `distribution ... serves prod/web/os instead of dev/web/os`. Move it back or delete it. A
  distribution that the database records keeps its path, also after you move it.
* Two views can derive the same snapshot repository name: view `a-b` with repository `c` and view
  `a` with repository `b-c` both give `pulp-tui-cv-a-b-c`. The second view is refused with
  `... belongs to content view a-b (label pulp_tui_cv=a-b): view a with repository b-c derives
  the same name`. Create the second view under another name.
* Distribution names can collide in the same way: view `web` in `Library` with repository `b-c`
  and view `web-Library` in environment `b` with repository `c` both give
  `pulp-tui-cv-web-Library-b-c`. Promote (and its preview) refuses with `... belongs to content
  view web-Library in environment b (labels ...): view web in environment Library with
  repository b-c derives the same name`. Rename the view, the environment or the repository.
* An object without the ID label gets it at its next change.

### SQLite as the shared database

`sqlite:///srv/pulp-tui/cv.db` is safe only when all operators use one host (for example a jump
server). **Do not put the file on a network share (NFS, SMB):** SQLite locks do not work there,
and the file can become damaged. For several hosts, use PostgreSQL.

Each operator must be able to write the file and its `-wal` and `-shm` files. Use a group
directory with the setgid bit (`chmod 2770`). After `db migrate`, make the file group-writable
(`chmod 660`).

## Protect Content View objects (Pulp RBAC)

Other Pulp clients (`pulp` CLI, scripts) do not know the pulp-tui rules. A user with write access
to a snapshot repository can break published versions:

| Change by another client                    | Result                                          |
| ------------------------------------------- | ----------------------------------------------- |
| add or remove content                       | no effect; the next publish replaces it         |
| set `retain_repo_versions`                  | old versions and rollback stop working          |
| delete the repository or a distribution     | the environments stop serving that repository   |
| point a distribution to another publication | wrong content; the drift check (**D**) shows it |

Only Pulp RBAC stops this:

1. **pulp-tui operators** get global roles (no object): `rpm.admin`, and for File
   `file.filerepository_owner`, `file.fileremote_owner`, `file.filepublication_owner`,
   `file.filedistribution_owner`. Operators of one shared database change the objects of each
   other, so object roles are not sufficient.
2. **Other users** get only viewer roles (`rpm.viewer`, `file.filerepository_viewer`,
   `file.fileremote_viewer`, `file.filepublication_viewer`, `file.filedistribution_viewer`) and
   creator roles (for example `rpm.rpmrepository_creator`, `rpm.rpmremote_creator`,
   `rpm.rpmpublication_creator`, `rpm.rpmdistribution_creator`, `file.file…_creator`). Pulp gives
   the creator the owner role of each new object only. When such a user makes a snapshot
   repository, Content View distribution or replica with the pulp-tui name and labels first,
   pulp-tui refuses it (see Database ID). A publication of a snapshot or replica version, or of
   a version that **D** or **b** pins, that such a user made (view permission on the repository
   is enough) is not reused: pulp-tui makes its own and says `publication ... is not reused: ...`.
3. **Do not give** `rpm.admin` or a global `*_owner` role to other users.

Assign roles on **Users** or **Groups**: **R**, then **c** with the role and an empty object. A
group such as `pulp-tui-operators` is easier to keep correct. RBAC does not stop superusers; keep
their number small. RBAC does not control downloads of served content (use content guards).

## Command line

```
pulp-tui [--config FILE] [-p|--profile NAME] [--data-dir DIR]   start the TUI
pulp-tui check                       test a profile non-interactively
pulp-tui export-cv [-o FILE]         export Content View definitions (JSON, no secrets)
pulp-tui import-cv FILE              import them (existing names are kept)
pulp-tui export-repos [-o FILE]      export repository and remote definitions (JSON, no secrets)
pulp-tui import-repos FILE           create the ones that the server does not have
pulp-tui db migrate                  create or upgrade the schema of the profile's database
pulp-tui --profile NAME db copy [--from PROFILE|local]
                                     copy Content View data into the database of NAME
pulp-tui config-example              print an example config
```

The global options also come from `$PULP_TUI_CONFIG`, `$PULP_TUI_PROFILE` and `$PULP_TUI_DATA_DIR`.
Logs go to `<data-dir>/pulp-tui.log`. Set the level with `PULP_TUI_LOG` (for example
`PULP_TUI_LOG=pulp_tui=debug`). Secrets are never logged. The commands show a control character
in text from the server or a file as an escape, for example `\u001b`, so it cannot change the
terminal.

**`export-cv`, `import-cv`, `db migrate`, `db copy`** use the Content View database of the
selected profile. `export-cv` and `import-cv` also use the Pulp server of the profile. `db migrate`
refuses a profile that uses the local file.

The `export-cv` file has `"format": 2`. It holds composites, components (by name), auto publish,
and the label and protection of Library (used only when an import creates Library). A format 1
file still imports.

* Versions are not exported, so `import-cv` (and **I** on Servers) imports each pin as `latest`
  with a warning, for example
  `warning: rocky9: component os was pinned to v1; imported as latest`. Pin it again with **e**.
* A component that the import does not find, or that is a composite, is skipped with a warning.
* A view or environment that exists with the same name is kept as it is, with a warning, for
  example `warning: content view web exists; not changed`. So a second run of the same file
  changes nothing and names each entry.
* The import writes in one transaction: when a write fails, nothing is imported.
* The file holds the repository hrefs of the server that exported it. For each view that it
  creates, `import-cv` finds each repository on the server of the profile by name and type, and
  stores the href of that server. So you can import into another server when it has repositories
  with the same names (copy them first with `export-repos` and `import-repos`). When one or more
  are missing, nothing is imported and the error names each one, for example
  `error: repositories not found on this server (by name and type): os (RPM, view web); nothing was imported`.
* `export-cv` writes the current Pulp name of each repository, also when you renamed it after you
  added it to the view. When a repository is gone from the server, nothing is exported and the
  error names each one, for example
  `error: repositories not found on this server: os (RPM, view web); nothing was exported`.

**`export-repos`, `import-repos`** use the Pulp server of the profile (in the TUI: **X** and **J**
on Servers). Use them to copy the repository setup to another server:

```
pulp-tui --profile old export-repos -o repos.json
pulp-tui --profile new import-repos repos.json
```

* The file holds the RPM, File and Deb remotes and repositories, and the ULN and Git remotes. A
  repository gets the remote of the same name on the target.
* A ULN remote needs its username and password, which the file never has. The import does not
  create it and says so:
  `RPM ULN remote ol8: not created: it needs password, username (not in the export); ...`. Add
  `"username"` and `"password"` to its `fields` in the file and import again, or create it by
  hand. A repository of that remote waits for it, as for a refused remote:
  `RPM repository ol8: not created: its remote ol8 was not created`.
* The export leaves out (with a `note:` line on stderr):
  * secrets (credentials, client keys, `sles_auth_token`, `headers`). The import names them:
    `warning: RPM remote os: set username, password again by hand (not in the export)`. Set them
    with **e** on Remotes.
  * signing services. Set them again with **e** on Repositories.
  * objects of Content Views and replication (`pulp_tui_*` labels, `UpstreamPulp`).
  * distributions, publications and content.
* `import-repos` never changes an existing object. It keeps it and prints the differences, for
  example `warning: RPM repository os exists; kept (differs: description)`. A field that the
  target does not have is left out with a warning. When Pulp refuses a create, the import goes on
  with the others and then fails with a list of every object not created (a repository waits for
  its refused remote). Run it again after the fix: it creates only what is missing.
