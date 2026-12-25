# flowmap

## 0.3.0

### Minor Changes

- [#25](https://github.com/stevethedev/flowmap/pull/25) [`dd8501d`](https://github.com/stevethedev/flowmap/commit/dd8501dc6eba06bf3eb93acdc7f3fbc72b02285c) Thanks [@stevethedev](https://github.com/stevethedev)! - See and look after the catalog in the app. The project menu's Catalog lists your `.flowmap/catalog.toml` entries by package, each with the calls and use cases it applies to, and marks entries no use case uses as stale. Filters show only stale or only dismissed entries. Flowmap's built-in entries are listed apart and cannot be changed. Edit opens an entry in the Teach panel with its choices filled in. Remove asks once more before removing it. Both keep your comments and the order of the other entries, and refuse if the file changed since it was listed. The inspector names the catalog entries behind a selected box or line, and a box that makes calls Flowmap cannot see into carries a "?" mark.

- [#21](https://github.com/stevethedev/flowmap/pull/21) [`1dbaa07`](https://github.com/stevethedev/flowmap/commit/1dbaa076f4983ccb3ae8e62814e09ab1f66ed614) Thanks [@stevethedev](https://github.com/stevethedev)! - Analyzing a codebase with a deep call graph, such as a compiler, no longer runs out of memory: a function reached the same way from many places is walked once, so Hedge's whole `hedge build` reads in about 16 seconds. Command-line programs now show the file system and the terminal as actors: what they read and write with `node:fs`, and what they print to `stdout` and `stderr`. Data made the same way from the same inputs on different paths are now one datum, so a few labels that were numbered apart (`decoded`, `decoded#2`) are now one.

- [#27](https://github.com/stevethedev/flowmap/pull/27) [`d05fe75`](https://github.com/stevethedev/flowmap/commit/d05fe75a63f8fedcc52df2d73119982d56b7bf69) Thanks [@stevethedev](https://github.com/stevethedev)! - Find use cases now also finds cron and node-schedule jobs, tRPC procedures, Next.js route handlers and DOM events, from
  `[[entry_point]]` catalog entries. Teach a call your team uses to register work (`registerJob(name, fn)`) as "Registers a
  function that runs later", and Find use cases lists each function it registers. A call an entry point names is no longer
  listed as unknown.

- [#26](https://github.com/stevethedev/flowmap/pull/26) [`c582815`](https://github.com/stevethedev/flowmap/commit/c5828154164d958c71c50411097591d339c6a54a) Thanks [@stevethedev](https://github.com/stevethedev)! - Find use cases does more before you add one. Try shows a suggestion's diagram on the canvas, marked "Preview, not saved". Its boxes open and close, and Back puts your diagram back; nothing is written or watched. Suggestions are grouped by package or folder. Those already added show Open instead of Add, and checkboxes add several in one go. While the panel is open, every suggestion runs in the background ("Analyzing 37/215"). Each row then shows what it reaches ("Database · OpenAI · 3 queues, 42 lines"), and the ones that reach most come first, with small flows such as a health check last.

- [#29](https://github.com/stevethedev/flowmap/pull/29) [`72f4b0b`](https://github.com/stevethedev/flowmap/commit/72f4b0bf411996c5e35faa392932fba203b71239) Thanks [@stevethedev](https://github.com/stevethedev)! - Find use cases now suggests a Scheduler use case for each repeatable job your code registers: a BullMQ `queue.add(name, job,
  { repeat })`, or your own queue client's add once its catalog entry names the options argument (`repeat_arg = 2`). The diagram
  shows the Scheduler starting the function that adds the job, and the system view links the queue to the stage that runs from
  it. A catalog entry on an interface's method now also covers your classes that implement it, and subpath exports such as
  `@acme/queue/memory` resolve to their source.

- [#28](https://github.com/stevethedev/flowmap/pull/28) [`473de46`](https://github.com/stevethedev/flowmap/commit/473de46f836480621ecf8d93b6e668328cea727f) Thanks [@stevethedev](https://github.com/stevethedev)! - Start a use case where you are: from a function's box in the inspector (a search hit takes you there), or from a function
  handed to a call Flowmap cannot see into (Diagnostics' "Start here"). You name it and who starts it; Flowmap writes the
  entry, by the call's key where it has one, so it survives edits above it. The ⋯ beside the use-case picker renames or
  removes the use case on screen. Adding a DOM event from Find use cases now keeps its event.

- [#23](https://github.com/stevethedev/flowmap/pull/23) [`e3c3a3b`](https://github.com/stevethedev/flowmap/commit/e3c3a3b25c52b2357194c4ca525c9b1d7a19baea) Thanks [@stevethedev](https://github.com/stevethedev)! - Teach Flowmap a call it cannot see into, from inside the app. Diagnostics lists the calls into outside packages that no catalog entry covers; Teach opens a panel where you say what the call does in plain words (sends data out, asks someone, reads or writes a store, runs a function, chains, or nothing that matters), click the argument it sends, and pick how widely the entry applies, with how many calls each choice covers across your use cases. Preview shows the change on the diagram, marked as Compare marks a commit, before anything is written; Save adds the entry to `.flowmap/catalog.toml` and redraws. The TOML the entry is written as can be seen and edited by hand.

- [#22](https://github.com/stevethedev/flowmap/pull/22) [`ade219c`](https://github.com/stevethedev/flowmap/commit/ade219c1280eaead545b5a44a2bc8c9033cc2f1c) Thanks [@stevethedev](https://github.com/stevethedev)! - Flowmap now lists the calls into outside packages that no catalog entry covers: `flowmap unknown <src> --entry …` prints each one with where it is called and the keys a catalog entry could take, with how many calls each would match. A `[[ignore]]` entry in `.flowmap/catalog.toml` marks a call as having no effect that matters. The app reads `.flowmap/*.toml` again when you edit them, so a catalog or use-case change shows without reopening the project.

- [#29](https://github.com/stevethedev/flowmap/pull/29) [`46f918d`](https://github.com/stevethedev/flowmap/commit/46f918d45fedd0d90f87b99e0a6dc30d5269d2b7) Thanks [@stevethedev](https://github.com/stevethedev)! - Flowmap now checks every use case when a project opens and after each save. Use cases whose function or site moved are
  marked in the picker ("2 use cases need attention"), with where they may have gone, found only from names in the code:
  the same function in another file, the one method left in its class, or the same key elsewhere. Preview a repair on the
  canvas before re-pointing, pick the function yourself through search, or remove the use case. A use case found by line is
  offered, once, the key of the call it is handed to, which survives edits above it.

- [#29](https://github.com/stevethedev/flowmap/pull/29) [`9b2dcb3`](https://github.com/stevethedev/flowmap/commit/9b2dcb3fc642df24def8f5e72c2d01b2fc1fb8b1) Thanks [@stevethedev](https://github.com/stevethedev)! - Unknown calls now include calls through an interface in your own code that nothing implements, such as a package's seam to
  HubSpot (`providers.hubspot.createDeal`). They are named by package and type (`@acme/crm` `Providers.hubspot.*`), so you can
  teach them as an actor from Diagnostics like a call into an outside package.

## 0.2.0

### Minor Changes

- [#14](https://github.com/stevethedev/flowmap/pull/14) [`b1dc564`](https://github.com/stevethedev/flowmap/commit/b1dc564bf5cb2a6e902f46b039aca988be4ce8f3) Thanks [@stevethedev](https://github.com/stevethedev)! - Flowmap can update itself. Shortly after it starts, and every few hours, it looks for a newer release and offers to install it, with what's new; the download's signature is checked before anything installs, and Flowmap restarts on the new version. The More menu checks now, and turns the automatic checks off or on.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Resting the pointer on a box dims what it does not touch, and pointing at a card lights its line. Traced, selected and hovered lines show their flow with moving dashes, and opening or closing a box glides the diagram into place. With reduced motion turned on, nothing moves.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - A new look for the diagram. Boxes take a shape and colour by kind: teal functions, plum stores, solid actors, folders with a tab, files with a folded corner. Each row reads `Exchange {given} For {got back}`, with every datum a chip you click to trace it. Selection and tracing are blue, and red now marks only problems. Light and dark themes both meet contrast checks, and the SVG export matches.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - One toolbar holds the project and use case, search (Cmd/Ctrl+K), Diagram or Outline, Compare, Diagnostics with its gap count, Export and a menu with Open folder and Find use cases. The canvas gets zoom controls and a status strip, and the side panel can be resized and hidden; Flowmap remembers its width.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - The diagram shows more as you zoom in. Zoomed out, boxes show their title, a red corner where there are gaps, and a count for each card, with a minimap on large diagrams. In between, cards show their data. Close up, everything shows. What you select or trace always shows in full.

### Patch Changes

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - A function taken out of an object a function returns now runs, so `const { mark } = useMarker(); mark(x)` is followed like `marker.mark(x)`. Custom React hooks used this way no longer leave an unresolved-call gap.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Comparing with an earlier commit reads the repository with gix 0.91, which fixes a crash and runaway memory use on crafted pack data (GHSA-x494-mj8g-cj27). Flowmap still reads no system, user or repository Git config.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Lines go around boxes instead of through them. The exchanges between two boxes share one line, with a card that has a row for each, and the card sits on its line instead of over other boxes. The SVG export draws the same lines and cards.

- [#17](https://github.com/stevethedev/flowmap/pull/17) [`bc3f138`](https://github.com/stevethedev/flowmap/commit/bc3f13865c9b4a66b088ca65ac9139632e422690) Thanks [@stevethedev](https://github.com/stevethedev)! - A new logo: an F routed from a blue datum, in the app icon, the toolbar and the first-run screen.

- [#19](https://github.com/stevethedev/flowmap/pull/19) [`4358823`](https://github.com/stevethedev/flowmap/commit/43588239e07c4ca4e9459a12dfb1dce6e32bf955) Thanks [@stevethedev](https://github.com/stevethedev)! - A quieter toolbar: the project's name opens a menu with Open folder and Find use cases, controls have no borders until you point at them, Compare shows the commit as a chip you can clear, and a narrow window (below 900 px, and now down to 660 px) folds search, the modes and Export away.
