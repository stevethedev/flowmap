//! Finding use cases in Ruby code (Rule 6.13), read without a walk and without running anything: each Rails route
//! (`config/routes.rb`) is the Client's, entering its controller's action, and each job's `perform` (`ActiveJob`,
//! Sidekiq) is the Queue's. Only an action or a `perform` the code defines, in one file, is offered: only those
//! analyze. Nothing under `test/` or `spec/` is offered.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use flowmap_model::Entry;
use flowmap_model::lang::Files;
use flowmap_model::suggestion::slug;
use ruby_prism::{CallNode, Node, Visit};

use crate::Code;
use crate::facts::{Link, LinkFact, line_of};
use crate::resolve::Index;

/// A use case found in the code, before it has an id: the base its id is made from, what it is called, its entry,
/// and where it is.
pub(crate) struct Offer {
    pub(crate) base: String,
    pub(crate) title: String,
    pub(crate) entry: Entry,
    pub(crate) at: String,
}

/// The HTTP methods a route names.
const VERBS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

/// What makes a class a job: a superclass or a module mixed in that Rails or Sidekiq defines, not the code.
const JOBS: [(Link, &str); 4] = [
    (Link::Superclass, "ActiveJob::Base"),
    (Link::Superclass, "ApplicationJob"),
    (Link::Include, "Sidekiq::Job"),
    (Link::Include, "Sidekiq::Worker"),
];

/// The routes of every routes file, in file order and the order each writes them, then every job's `perform`, in
/// file order. An entry offered twice to one actor (two routes to one action) is offered once, first.
pub(crate) fn offers(code: &Code, files: &Files, index: &Index<'_>) -> Vec<Offer> {
    let mut out = Vec::new();
    for (rel, text) in files.as_slice().iter().filter(|(rel, _)| is_routes(rel) && !is_test(rel) && code.facts.contains_key(rel)) {
        let parsed = ruby_prism::parse(text.as_bytes());
        let mut routes = Routes { scope: Scope::default(), found: Vec::new() };
        routes.visit(&parsed.node());
        out.extend(routes.found.into_iter().filter_map(|r| r.offer(index, rel)));
    }
    out.extend(jobs(code, index));
    let mut seen = BTreeSet::new();
    out.retain(|o| seen.insert((o.entry.entry.clone(), o.entry.actor.clone())));
    out
}

/// `config/routes.rb`, and the files it draws in (`config/routes/*.rb`).
fn is_routes(rel: &str) -> bool {
    let path = format!("/{rel}");
    path.ends_with("/config/routes.rb") || path.contains("/config/routes/") && Path::new(rel).extension().is_some_and(|x| x == "rb")
}

/// A file of the tests: under `test/` or `spec/`, or named so (`user_test.rb`, `user_spec.rb`).
fn is_test(rel: &str) -> bool {
    let mut parts = rel.split('/');
    let name = parts.next_back().unwrap_or_default();
    parts.any(|p| p == "test" || p == "spec") || name.ends_with("_test.rb") || name.ends_with("_spec.rb")
}

/// The file and line of `class`'s instance method `name`, when one file outside the tests defines it.
fn defined<'c>(index: &Index<'c>, class: &str, name: &str) -> Option<(&'c str, u32)> {
    let mut found = index.defined_in(class, false, name).into_iter().filter(|(rel, _)| !is_test(rel));
    let (file, fact) = found.next()?;
    found.next().is_none().then_some((file, fact.line))
}

/// Every job's `perform`: a class some of whose ancestors (as `Index::ancestors` finds them) name a job's
/// superclass or module (`JOBS`) that the code does not define.
fn jobs(code: &Code, index: &Index<'_>) -> Vec<Offer> {
    let mut links: BTreeMap<&str, Vec<&LinkFact>> = BTreeMap::new();
    for l in code.facts.values().flat_map(|f| &f.links) {
        links.entry(l.owner.as_str()).or_default().push(l);
    }
    let marked = |owner: &str| {
        links.get(owner).into_iter().flatten().any(|l| {
            let written = l.written.strip_prefix("::").unwrap_or(&l.written);
            JOBS.contains(&(l.kind, written)) && index.constant(l.nesting.as_deref(), &l.written).is_none()
        })
    };
    let classes: BTreeSet<&str> = code
        .facts
        .iter()
        .filter(|(rel, _)| !is_test(rel))
        .flat_map(|(_, f)| f.methods.iter().filter(|m| !m.singleton && m.name == "perform").filter_map(|m| m.owner.as_deref()))
        .collect();
    let mut out: Vec<Offer> = classes
        .into_iter()
        .filter(|class| index.ancestors(class, false).iter().any(|(a, _)| marked(a)))
        .filter_map(|class| {
            let (file, line) = defined(index, class, "perform")?;
            let entry = Entry { entry: format!("{file}#{class}#perform"), actor: "Queue".into(), event: None, site: None, language: None };
            Some(Offer { base: slug(class), title: class.to_owned(), entry, at: format!("{file}:{line}") })
        })
        .collect();
    out.sort_by(|a, b| a.at.cmp(&b.at));
    out
}

/// `admin/posts` is `Admin::PostsController`, as Rails names a controller.
fn controller_class(controller: &str) -> String {
    let camel = |part: &str| -> String {
        part.split('_')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            })
            .collect()
    };
    let parts: Vec<String> = controller.split('/').filter(|p| !p.is_empty()).map(camel).collect();
    format!("{}Controller", parts.join("::"))
}

/// `posts` from `post`, as Rails names a resource's controller by its plural (`resource :profile` is
/// `ProfilesController`). Only the regular plurals: an irregular one is a controller the code does not define.
fn plural(name: &str) -> String {
    let consonant_y = name.strip_suffix('y').filter(|stem| !stem.ends_with(['a', 'e', 'i', 'o', 'u']));
    let sibilant = ["s", "x", "z", "ch", "sh"].iter().any(|end| name.ends_with(end));
    match consonant_y {
        Some(stem) => format!("{stem}ies"),
        None if sibilant => format!("{name}es"),
        None => format!("{name}s"),
    }
}

/// `post` from `posts`, for a nested resource's parameter (`/posts/:post_id/comments`).
fn singular(name: &str) -> String {
    let sibilant = || ["ses", "xes", "zes", "ches", "shes"].iter().any(|end| name.ends_with(end));
    match name.strip_suffix("ies") {
        Some(stem) => format!("{stem}y"),
        None if sibilant() => name.strip_suffix("es").unwrap_or(name).to_owned(),
        None => name.strip_suffix('s').unwrap_or(name).to_owned(),
    }
}

/// `a` joined to `b` with one `/` between: a route's path in its scope.
fn join(a: &str, b: &str) -> String {
    let b = b.trim_matches('/');
    match (a.trim_end_matches('/'), b) {
        (a, "") => {
            if a.is_empty() {
                "/".into()
            } else {
                a.to_owned()
            }
        }
        (a, b) => format!("{a}/{b}"),
    }
}

/// The target Rails gives a path of words with a `/` and nothing to route it to (its `using_match_shorthand?`):
/// `stories/fetch_url_attributes` is `stories#fetch_url_attributes`, `reports/weekly-summary` `reports#weekly_summary`.
fn shorthand(path: &str) -> Option<String> {
    let path = path.strip_suffix("(.:format)").unwrap_or(path);
    let rest = path.strip_prefix('/').unwrap_or(path);
    let words = |s: &str| !s.is_empty() && s.chars().all(|c| c == '-' || c == '_' || c.is_ascii_alphanumeric());
    let (first, tail) = rest.split_once('/')?;
    let (controller, action) = rest.rsplit_once('/')?;
    (words(first) && tail.split('/').all(|p| p.is_empty() || words(p))).then(|| format!("{controller}#{action}").replace('-', "_"))
}

/// A symbol's or string's text.
fn word(node: &Node<'_>) -> Option<String> {
    let bytes = node.as_symbol_node().map(|s| s.unescaped().to_vec()).or_else(|| node.as_string_node().map(|s| s.unescaped().to_vec()))?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a route call is handed: its words (`:posts`, `"/about"`), its options by key (`to:`, `only:`), and a
/// path given with `=>` (`"signup" => "users#create"`) as its path and target.
#[derive(Default)]
struct Args<'pr> {
    words: Vec<String>,
    options: BTreeMap<String, Node<'pr>>,
    rocket: Option<(String, String)>,
}

impl<'pr> Args<'pr> {
    fn of(call: &CallNode<'pr>) -> Self {
        let mut out = Self::default();
        for a in call.arguments().iter().flat_map(|a| a.arguments().iter()) {
            if let Some(hash) = a.as_keyword_hash_node() {
                for e in &hash.elements() {
                    let Some(assoc) = e.as_assoc_node() else { continue };
                    let (key, value) = (assoc.key(), assoc.value());
                    match (key.as_symbol_node(), word(&key), word(&value)) {
                        (Some(_), Some(k), _) => {
                            out.options.insert(k, value);
                        }
                        (None, Some(path), Some(target)) => out.rocket = Some((path, target)),
                        _ => {}
                    }
                }
            } else if let Some(w) = word(&a) {
                out.words.push(w);
            }
        }
        out
    }

    fn option(&self, key: &str) -> Option<String> {
        self.options.get(key).and_then(word)
    }

    /// `only:` or `except:`'s actions: one word or an array of them.
    fn actions(&self, key: &str) -> Option<BTreeSet<String>> {
        let node = self.options.get(key)?;
        Some(
            node.as_array_node()
                .map_or_else(|| word(node).into_iter().collect(), |a| a.elements().iter().filter_map(|e| word(&e)).collect()),
        )
    }
}

/// Where a route is written: the path and controller module its `namespace` and `scope` blocks give it, and the
/// resource it is inside, if any.
#[derive(Clone, Debug, Default)]
struct Scope {
    path: String,
    /// `admin/`, for `namespace :admin`.
    module: String,
    resource: Option<Resource>,
}

/// A `resources` or `resource` block: its controller, and the path its member and collection routes are under.
#[derive(Clone, Debug)]
struct Resource {
    controller: String,
    member: String,
    collection: String,
}

/// A route as written: its method, path, controller (`admin/posts`), action and line.
struct Route {
    verb: &'static str,
    path: String,
    controller: String,
    action: String,
    line: u32,
}

impl Route {
    /// The route as a use case: the Client entering its controller's action, when the code defines it.
    fn offer(self, index: &Index<'_>, file: &str) -> Option<Offer> {
        let class = controller_class(&self.controller);
        let (defined_in, _) = defined(index, &class, &self.action)?;
        let title = format!("{} {}", self.verb.to_uppercase(), self.path);
        let entry = Entry {
            entry: format!("{defined_in}#{class}#{}", self.action),
            actor: "Client".into(),
            event: None,
            site: None,
            language: None,
        };
        Some(Offer { base: slug(&title), title, entry, at: format!("{file}:{}", self.line) })
    }
}

/// The actions a plural resource has, in the order Rails makes them, with their method and the path after the
/// resource's (`""` the collection, `":id"` a member).
const PLURAL: [(&str, &str, &str); 7] = [
    ("index", "get", ""),
    ("create", "post", ""),
    ("new", "get", "new"),
    ("edit", "get", ":id/edit"),
    ("show", "get", ":id"),
    ("update", "patch", ":id"),
    ("destroy", "delete", ":id"),
];

/// A singular resource's (`resource :profile`): no index, and no `:id`.
const SINGULAR: [(&str, &str, &str); 6] = [
    ("create", "post", ""),
    ("new", "get", "new"),
    ("edit", "get", "edit"),
    ("show", "get", ""),
    ("update", "patch", ""),
    ("destroy", "delete", ""),
];

/// The routes a routes file draws, read from its calls without running them. A block of a call it does not know
/// (`Rails.application.routes.draw`, `constraints`, an `if`) holds routes of the same scope; `concern` defines
/// routes for later and draws none.
struct Routes {
    scope: Scope,
    found: Vec<Route>,
}

impl Routes {
    /// `body` read with `scope`, then the scope as it was.
    fn within(&mut self, scope: Scope, body: Option<Node<'_>>) {
        let outer = std::mem::replace(&mut self.scope, scope);
        if let Some(body) = body {
            self.visit(&body);
        }
        self.scope = outer;
    }

    /// `get "/about", to: "pages#about"`, `post "signup" => "users#create"`, `get :search` in a resource, `get
    /// "/stats", controller: :reports, action: :stats`, `post "stories/preview"` (`shorthand`), for each of `verbs`.
    fn verb(&mut self, verbs: &[&'static str], args: &Args<'_>, line: u32) {
        let (path, target) = if let Some((path, target)) = &args.rocket {
            (path.clone(), Some(target.clone()))
        } else {
            let path = args.words.first().cloned().unwrap_or_default();
            // Rails skips the shorthand only for `to:` or `action:`; a bare `controller:` is taken as routing it too, as
            // the path then names a controller it overrides.
            let routed = args.options.contains_key("to") || args.options.contains_key("controller");
            let target = args.option("to").or_else(|| if routed { None } else { shorthand(&path) });
            (path, target)
        };
        let (controller, action, path) = match (target.as_deref().and_then(|t| t.split_once('#')), &self.scope.resource) {
            (Some((c, a)), _) => (format!("{}{c}", self.scope.module), a.to_owned(), join(&self.scope.path, &path)),
            // Any other `to:` (`redirect("/new")`, a Rack app) names no action.
            (None, _) if args.options.contains_key("to") => return,
            (None, _) if args.options.contains_key("controller") => {
                let Some((c, a)) = args.option("controller").zip(args.option("action")) else { return };
                (format!("{}{c}", self.scope.module), a, join(&self.scope.path, &path))
            }
            (None, Some(r)) if !path.is_empty() => (r.controller.clone(), path.trim_matches('/').to_owned(), join(&self.scope.path, &path)),
            _ => return,
        };
        for verb in verbs {
            self.found.push(Route { verb, path: path.clone(), controller: controller.clone(), action: action.clone(), line });
        }
    }

    /// `resources :posts` and `resource :profile`, with `only:`, `except:` and `controller:`, and their block.
    fn resources(&mut self, plural: bool, args: &Args<'_>, block: Option<&Node<'_>>, line: u32) {
        let (only, except) = (args.actions("only"), args.actions("except"));
        for name in &args.words {
            let controller = format!(
                "{}{}",
                self.scope.module,
                args.option("controller").unwrap_or_else(|| if plural { name.clone() } else { self::plural(name) })
            );
            let collection = join(&self.scope.path, name);
            let member = if plural { join(&collection, ":id") } else { collection.clone() };
            let actions: &[(&str, &'static str, &str)] = if plural { &PLURAL } else { &SINGULAR };
            for (action, verb, after) in actions {
                let kept = only.as_ref().is_none_or(|o| o.contains(*action)) && except.as_ref().is_none_or(|e| !e.contains(*action));
                if kept {
                    let path = join(&collection, after);
                    self.found.push(Route { verb, path, controller: controller.clone(), action: (*action).to_owned(), line });
                }
            }
            let nested = if plural { join(&collection, &format!(":{}_id", singular(name))) } else { collection.clone() };
            let resource = Resource { controller, member, collection: collection.clone() };
            let scope = Scope { path: nested, module: self.scope.module.clone(), resource: Some(resource) };
            self.within(scope, block.and_then(Node::as_block_node).and_then(|b| b.body()));
        }
    }
}

impl<'pr> Visit<'pr> for Routes {
    fn visit_call_node(&mut self, node: &CallNode<'pr>) {
        let name = String::from_utf8_lossy(node.name().as_slice()).into_owned();
        let block = node.block();
        let body = block.as_ref().and_then(Node::as_block_node).and_then(|b| b.body());
        let line = line_of(node.location().start_line());
        if node.receiver().is_some() {
            ruby_prism::visit_call_node(self, node);
            return;
        }
        let args = Args::of(node);
        match name.as_str() {
            verb if VERBS.contains(&verb) => {
                let verb = VERBS.iter().find(|v| **v == verb).copied().unwrap_or("get");
                self.verb(&[verb], &args, line);
            }
            // `match` names its methods with `via:`; with none, Rails draws no route.
            "match" => {
                let verbs: Vec<&'static str> = args
                    .actions("via")
                    .into_iter()
                    .flatten()
                    .filter_map(|v| if v == "all" { Some("any") } else { VERBS.iter().find(|w| **w == v).copied() })
                    .collect();
                self.verb(&verbs, &args, line);
            }
            "root" => {
                let target = args.option("to").or_else(|| args.words.first().cloned());
                if let Some((c, a)) = target.as_deref().and_then(|t| t.split_once('#')) {
                    let path = join(&self.scope.path, "");
                    self.found.push(Route {
                        verb: "get",
                        path,
                        controller: format!("{}{c}", self.scope.module),
                        action: a.to_owned(),
                        line,
                    });
                }
            }
            "resources" | "resource" => self.resources(name == "resources", &args, block.as_ref(), line),
            "member" | "collection" => {
                let Some(r) = self.scope.resource.clone() else { return };
                let path = if name == "member" { r.member } else { r.collection };
                self.within(Scope { path, ..self.scope.clone() }, body);
            }
            "namespace" => {
                let Some(ns) = args.words.first() else { return };
                let scope = Scope { path: join(&self.scope.path, ns), module: format!("{}{ns}/", self.scope.module), resource: None };
                self.within(scope, body);
            }
            "scope" => {
                let path = args.option("path").or_else(|| args.words.first().cloned()).unwrap_or_default();
                let module = args.option("module").map_or_else(|| self.scope.module.clone(), |m| format!("{}{m}/", self.scope.module));
                self.within(Scope { path: join(&self.scope.path, &path), module, resource: self.scope.resource.clone() }, body);
            }
            "concern" => {}
            _ => ruby_prism::visit_call_node(self, node),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(list: &[(&str, &str)]) -> Vec<String> {
        let files = Files::new(list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect());
        let code = Code::read(&files);
        let index = Index::new(&code.facts);
        offers(&code, &files, &index)
            .into_iter()
            .map(|o| format!("{} | {} | {} | {} | {}", o.base, o.title, o.entry.entry, o.entry.actor, o.at))
            .collect()
    }

    fn controller(class: &str, actions: &[&str]) -> String {
        let defs = actions.join("; end\n  def ");
        format!("class {class} < ApplicationController\n  def {defs}; end\nend\n")
    }

    const ROUTES: &str = "\
Rails.application.routes.draw do
  root \"home#index\"
  get \"/about\", to: \"pages#about\"
  post \"signup\" => \"users#create\"
  resources :posts, only: [:index, :show] do
    resources :comments, except: :destroy
    member do
      post :publish
    end
    collection do
      get :search
    end
  end
  resource :profile, only: :show
  namespace :admin do
    resources :users, only: :index
  end
  scope \"/api\", module: :api do
    get \"status\", to: \"health#show\"
  end
  get \"/missing\", to: \"pages#missing\"
  concern :commentable do
    resources :notes
  end
end
";

    #[test]
    fn each_route_enters_its_controller_s_action() {
        let comments = controller("CommentsController", &["index", "create", "new", "edit", "show", "update", "destroy"]);
        let posts = controller("PostsController", &["index", "show", "publish", "search"]);
        let list = [
            ("config/routes.rb", ROUTES),
            ("app/controllers/home_controller.rb", &controller("HomeController", &["index"])),
            ("app/controllers/pages_controller.rb", &controller("PagesController", &["about"])),
            ("app/controllers/users_controller.rb", &controller("UsersController", &["create"])),
            ("app/controllers/posts_controller.rb", &posts),
            ("app/controllers/comments_controller.rb", &comments),
            ("app/controllers/profiles_controller.rb", &controller("ProfilesController", &["show"])),
            ("app/controllers/admin/users_controller.rb", "module Admin\n  class UsersController\n    def index; end\n  end\nend\n"),
            ("app/controllers/api/health_controller.rb", "class Api::HealthController\n  def show; end\nend\n"),
            ("app/controllers/notes_controller.rb", &controller("NotesController", &["index"])),
            // An engine's test app is a test.
            ("spec/dummy/config/routes.rb", "Rails.application.routes.draw do\n  get \"/x\", to: \"dummy#index\"\nend\n"),
            ("app/controllers/dummy_controller.rb", &controller("DummyController", &["index"])),
        ];
        let c = "app/controllers";
        assert_eq!(
            found(&list),
            [
                format!("get | GET / | {c}/home_controller.rb#HomeController#index | Client | config/routes.rb:2"),
                format!("get-about | GET /about | {c}/pages_controller.rb#PagesController#about | Client | config/routes.rb:3"),
                format!("post-signup | POST /signup | {c}/users_controller.rb#UsersController#create | Client | config/routes.rb:4"),
                format!("get-posts | GET /posts | {c}/posts_controller.rb#PostsController#index | Client | config/routes.rb:5"),
                format!("get-posts-id | GET /posts/:id | {c}/posts_controller.rb#PostsController#show | Client | config/routes.rb:5"),
                format!(
                    "get-posts-post-id-comments | GET /posts/:post_id/comments | {c}/comments_controller.rb#CommentsController#index | \
                     Client | config/routes.rb:6"
                ),
                format!(
                    "post-posts-post-id-comments | POST /posts/:post_id/comments | {c}/comments_controller.rb#CommentsController#create | \
                     Client | config/routes.rb:6"
                ),
                format!(
                    "get-posts-post-id-comments-new | GET /posts/:post_id/comments/new | \
                     {c}/comments_controller.rb#CommentsController#new | Client | config/routes.rb:6"
                ),
                format!(
                    "get-posts-post-id-comments-id-edit | GET /posts/:post_id/comments/:id/edit | \
                     {c}/comments_controller.rb#CommentsController#edit | Client | config/routes.rb:6"
                ),
                format!(
                    "get-posts-post-id-comments-id | GET /posts/:post_id/comments/:id | \
                     {c}/comments_controller.rb#CommentsController#show | Client | config/routes.rb:6"
                ),
                format!(
                    "patch-posts-post-id-comments-id | PATCH /posts/:post_id/comments/:id | \
                     {c}/comments_controller.rb#CommentsController#update | Client | config/routes.rb:6"
                ),
                format!(
                    "post-posts-id-publish | POST /posts/:id/publish | {c}/posts_controller.rb#PostsController#publish | Client | \
                     config/routes.rb:8"
                ),
                format!(
                    "get-posts-search | GET /posts/search | {c}/posts_controller.rb#PostsController#search | Client | config/routes.rb:11"
                ),
                format!("get-profile | GET /profile | {c}/profiles_controller.rb#ProfilesController#show | Client | config/routes.rb:14"),
                format!(
                    "get-admin-users | GET /admin/users | {c}/admin/users_controller.rb#Admin::UsersController#index | Client | \
                     config/routes.rb:16"
                ),
                format!(
                    "get-api-status | GET /api/status | {c}/api/health_controller.rb#Api::HealthController#show | Client | \
                     config/routes.rb:19"
                ),
            ]
        );
    }

    #[test]
    fn a_route_to_an_action_the_code_does_not_define_in_one_file_is_not_offered() {
        let list = [
            (
                "config/routes.rb",
                "Rails.application.routes.draw do\n  get \"/a\", to: \"twice#show\"\n  get \"/b\", to: \"kid#show\"\nend\n",
            ),
            // Reopened in two files, the action is not one entry; one inherited is the superclass's, not the route's.
            ("app/controllers/twice_controller.rb", &controller("TwiceController", &["show"])),
            ("app/controllers/twice_again.rb", &controller("TwiceController", &["show"])),
            ("app/controllers/base_controller.rb", &controller("BaseController", &["show"])),
            ("app/controllers/kid_controller.rb", "class KidController < BaseController\nend\n"),
        ];
        assert_eq!(found(&list), Vec::<String>::new());
    }

    // A `to:` that is not `controller#action` (a redirect, a Rack app) names no action, even in a resource.
    #[test]
    fn a_redirect_is_not_an_action() {
        let list = [
            (
                "config/routes.rb",
                "resources :posts, only: [] do\n  get \"old\", to: redirect(\"/new\")\n  get \"feed\", to: FeedApp\nend\n",
            ),
            ("app/controllers/posts_controller.rb", &controller("PostsController", &["old", "feed"])),
        ];
        assert_eq!(found(&list), Vec::<String>::new());
    }

    #[test]
    fn routes_to_one_action_are_one_use_case_the_first() {
        let list = [
            (
                "config/routes.rb",
                "Rails.application.routes.draw do\n  resources :posts, only: :update\n  post \"/p\", to: \"posts#update\"\nend\n",
            ),
            ("app/controllers/posts_controller.rb", &controller("PostsController", &["update"])),
        ];
        assert_eq!(
            found(&list),
            [
                "patch-posts-id | PATCH /posts/:id | app/controllers/posts_controller.rb#PostsController#update | Client | config/routes.rb:2"
            ]
        );
    }

    #[test]
    fn a_route_names_its_action_by_controller_and_action_or_in_a_route_file_drawn_in() {
        let list = [
            ("config/routes/admin.rb", "get \"/stats\", controller: :reports, action: :stats\n"),
            ("app/controllers/reports_controller.rb", &controller("ReportsController", &["stats"])),
        ];
        assert_eq!(
            found(&list),
            ["get-stats | GET /stats | app/controllers/reports_controller.rb#ReportsController#stats | Client | config/routes/admin.rb:1"]
        );
    }

    // `match` draws a route for each method its `via:` names (`:all` is any), the first of them offered; one with no
    // `via:` Rails refuses, so it draws none.
    #[test]
    fn a_match_route_is_each_method_it_names() {
        let list = [
            (
                "config/routes.rb",
                "match \"/login/reset\" => \"login#reset\", :via => [:get, :post]\nmatch \"/ping\", to: \"login#ping\", via: :all\n\
                 match \"/new\", to: \"login#fresh\", via: :post\nmatch \"/nowhere\" => \"login#nowhere\"\n",
            ),
            ("app/controllers/login_controller.rb", &controller("LoginController", &["reset", "ping", "fresh", "nowhere"])),
        ];
        let c = "app/controllers/login_controller.rb#LoginController";
        assert_eq!(
            found(&list),
            [
                format!("get-login-reset | GET /login/reset | {c}#reset | Client | config/routes.rb:1"),
                format!("any-ping | ANY /ping | {c}#ping | Client | config/routes.rb:2"),
                format!("post-new | POST /new | {c}#fresh | Client | config/routes.rb:3"),
            ]
        );
    }

    // A path of a controller and an action, with nothing to route it to, is that action (Rails' `using_match_shorthand?`):
    // `stories/fetch_url_attributes` is `stories#fetch_url_attributes`, in its namespace's module, a dash an underscore.
    // One with no `/`, or with a segment that is not a word (`:id`), names none, and so does one with a `to:` of its own,
    // even a `to:` that names no action (`redirect`).
    #[test]
    fn a_path_of_a_controller_and_an_action_is_that_action() {
        let list = [
            (
                "config/routes.rb",
                "post \"/stories/fetch_url_attributes\", format: \"json\"\nnamespace :admin do\n  get \"reports/weekly-summary\"\nend\n\
                 get \"about\"\nget \"/stories/:id/card\"\nget \"/stories/old\", to: redirect(\"/s\")\n",
            ),
            ("app/controllers/stories_controller.rb", &controller("StoriesController", &["fetch_url_attributes", "card", "about", "old"])),
            ("app/controllers/admin/reports_controller.rb", &controller("Admin::ReportsController", &["weekly_summary"])),
        ];
        let c = "app/controllers";
        assert_eq!(
            found(&list),
            [
                format!(
                    "post-stories-fetch-url-attributes | POST /stories/fetch_url_attributes | \
                     {c}/stories_controller.rb#StoriesController#fetch_url_attributes | Client | config/routes.rb:1"
                ),
                format!(
                    "get-admin-reports-weekly-summary | GET /admin/reports/weekly-summary | \
                     {c}/admin/reports_controller.rb#Admin::ReportsController#weekly_summary | Client | config/routes.rb:3"
                ),
            ]
        );
    }

    #[test]
    fn a_shorthand_is_a_path_of_words_with_a_slash() {
        assert_eq!(shorthand("/stories/preview").as_deref(), Some("stories#preview"));
        assert_eq!(shorthand("posts/search(.:format)").as_deref(), Some("posts#search"));
        assert_eq!(shorthand("admin/weekly-report/show").as_deref(), Some("admin/weekly_report#show"));
        assert_eq!(shorthand("/stories/:id/card"), None);
        assert_eq!(shorthand(":locale/posts"), None);
        assert_eq!(shorthand("about"), None);
    }

    // `resource :category` is `CategoriesController`; `resources :boxes do resources :items` is under `:box_id`.
    #[test]
    fn resources_are_named_by_their_regular_plurals() {
        let pairs = [
            ("post", "posts"),
            ("category", "categories"),
            ("key", "keys"),
            ("box", "boxes"),
            ("address", "addresses"),
            ("match", "matches"),
        ];
        for (one, many) in pairs {
            assert_eq!((plural(one), singular(many)), (many.to_owned(), one.to_owned()));
        }
        assert_eq!(controller_class("admin/user_sessions"), "Admin::UserSessionsController");
    }

    #[test]
    fn a_job_s_perform_is_the_queue_s() {
        let list = [
            ("app/jobs/application_job.rb", "class ApplicationJob < ActiveJob::Base\nend\n"),
            ("app/jobs/report_job.rb", "class ReportJob < ApplicationJob\n  def perform(report_id); end\nend\n"),
            ("app/workers/mail_worker.rb", "class MailWorker\n  include Sidekiq::Job\n\n  def perform(to); end\nend\n"),
            ("app/workers/legacy.rb", "module Jobs\n  class Legacy\n    include ::Sidekiq::Worker\n    def perform; end\n  end\nend\n"),
            // A module mixed in that includes Sidekiq's makes a job too.
            ("app/workers/queued.rb", "module Queued\n  include Sidekiq::Job\nend\n"),
            ("app/workers/sweep.rb", "class Sweep\n  include Queued\n  def perform; end\nend\n"),
            ("app/models/plain.rb", "class Plain\n  def perform; end\nend\n"),
            ("spec/jobs/fake_job.rb", "class FakeJob < ApplicationJob\n  def perform; end\nend\n"),
            ("test/jobs/report_job_test.rb", "class OtherJob < ApplicationJob\n  def perform; end\nend\n"),
        ];
        assert_eq!(
            found(&list),
            [
                "report-job | ReportJob | app/jobs/report_job.rb#ReportJob#perform | Queue | app/jobs/report_job.rb:2",
                "jobs-legacy | Jobs::Legacy | app/workers/legacy.rb#Jobs::Legacy#perform | Queue | app/workers/legacy.rb:4",
                "mail-worker | MailWorker | app/workers/mail_worker.rb#MailWorker#perform | Queue | app/workers/mail_worker.rb:4",
                "sweep | Sweep | app/workers/sweep.rb#Sweep#perform | Queue | app/workers/sweep.rb:3",
            ]
        );
    }
}
