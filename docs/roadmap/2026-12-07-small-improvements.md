# Small improvements (2026-12-07)

**Status:** report only. A brainstorm workflow ran on 2026-12-07 at e994fb0. Nothing is built.

## 0. TL;DR

Six explorers each looked at the app through one lens: the GM at the table, the GM in prep, first run and recovery, keyboard and focus, one vocabulary, and a kill list. They proposed 26 day-sized improvements. One adversarial critic per idea checked it against the code and these filters:

- It earns its surface.
- It rests on a general concept, not one system or one use.
- It uses a note, not a new kind.
- It drives the existing surface rather than opening a new one.
- It needs no cloud and locks no data into a format.

All 26 survived, some only after a rework. Zero drops means the critique was soft, so treat the lower-ranked items with suspicion. A stricter pass (3 skeptics per idea, majority vote to kill) is still an option.

Most of the value sits in **keys at the table** and **logs and messages in recovery**. The removals are mostly settings that nobody should have to think about.

---

## 1. Roadmap

Group the work into passes by the surface each one touches, so every pass edits `keybindings.ts`, the shortcut sheet, the guides and the CHANGELOG once. Ship each pass as its own commit or commits on main. Passes 1–3 are about two to three days each.

### Pass 1: keys at the table (top 10: #1, #2, #3, #4, #8)

Five S items, all in Foresight, Augury, Play and the shell key map:

1. Foresight ↵ / ⌘O on the selected row (#1), with ⇧⌫ for the previous turn (#8) in the same file.
2. Augury: a key press gives the keyboard to the formula field (#2). Update the line in the Augury design doc §9.
3. Play: A spends the focused or live beat (#3).
4. ⌘J works globally (#4).
5. Close the pass with one update to the shortcut sheet, the Foresight, Augury and Command guides, and the CHANGELOG.

**Decide in this pass:** whether Command's ⇧Space also gets a back chord, to pair with #8.

### Pass 2: recovery (top 10: #9, #10; Removals #1; Also kept: Sidecar failure note)

All of these touch the paths from errors to the logs:

1. Keep the previous run's logs (#10). This touches `src-tauri/`, so run the local `npm run tauri build` before the next tag (AGENTS.md CI rule 3).
2. The embedder-down state and its copy (#9).
3. Remove the errors from the [sync] prompt (Removals #1). **Decide:** what a deleted subfolder inside a reachable library shows once the prompt no longer covers it.
4. The Sidecar failure note can be dismissed and names the Sidecar (Also kept).
5. Update Help → Troubleshooting once at the end.

### Pass 3: prep and cross-window keys (top 10: #5, #6, #7; Removals #2)

1. ⇧F10 opens the row menu on search hits (#5).
2. A sent hit is named after its leaf heading (#6). Notes already sent keep their names, and only new sends change. Say so in the CHANGELOG.
3. ⌘K works while Legend Lore is popped out (#7). This closes the "chords dead while LL popped out" item.
4. ⌘S and ⌘N no longer leak into Legend Lore (Removals #2).

### Pass 4: settings removals (Removals #3–#6)

One pass through Settings:

1. "Spend beats on launch". The Rust and sidecar parts mean a local tauri build before the next tag.
2. The "Spacing-variant expansion" row.
3. The "deselect folder" link.
4. The four "When changes are detected" rows. **Decide first:** whether losing auto-index on the periodic check is acceptable. If not, keep this one and drop it from the pass.

Leave the dead `settings.py` fields in place for one release, then remove them.

### Pass 5 (optional): one vocabulary polish

Do this pass only after passes 1–4 have shipped and been used.

- The shared menu keys in CommandMenu (M). It pairs naturally with pass 1, so move it there if the menus feel dead at the table.
- One shared `.prose` block (M).
- The `.key-well` recipe in app.css, the hover on the folder and source keys, and the '+' keys (S each).

### Held: decide after pass 3

These are two M additions to the prep flow. Run each through a "does it earn its surface" check once #5 and #6 are in use, since keyboard Send to Command may make one or both unnecessary:

- A sent hit joins the armed beat.
- Drag a search hit onto a track, beat or the Shelf.

### Release

Passes 1–4 fit one minor release. Passes 2 and 4 both touch `src-tauri/`, so run the local build steps in AGENTS.md before tagging.

---

## 2. Findings

Each item gives the GM moment, the change, the files, the size and the evidence (file:line at e994fb0). In "Top 10", the order is GM impact ÷ size (S=1, M=2).

### Top 10

Ranked by critic impact ÷ size (S=1, M=2). Ties are broken by how strong the evidence is.

1. **Foresight's selected row takes ↵ (edit its first cell) and ⌘O (open its linked note)** (S, table + keys, merged). GM moment: a player says "the ogre takes 9". The GM walks to the row with J/K, then has to click a narrow cell to type -9. Checking a stat block needs a right-click. Change: in the bindKeys handler, ↵ sets `editing = {row: selected ?? enc.turn, col: 1}`. `enterCell` already does the ±N arithmetic, and ↵ keeps the edit. ⌘O calls `openLinked` when the row has a link. Add `foresight.edit` and `foresight.open` to keybindings.ts. Change the menu's Open note item to `keyed(…)`. Add one sentence to `foresight_guide_rows_desc` and `foresight_guide_cells`. A later option: Tab keeps the edit and opens col+1. ⌘⌫ to remove a row is left out on purpose, because Foresight has no undo. Files: src/lib/foresight/ForesightPanel.svelte, src/lib/shell/keybindings.ts, messages/en.json. Evidence: ForesightPanel.svelte:826-859 (no Enter or ⌘O); :1060-1068 (a cell opens only on click); :575-581 (moveSelection already falls back to the turn row); :660-671 (Open note is not keyed); encounter.ts:143-153; en.json:1596 "Click a cell to write in it".

2. **A clicked Augury key hands the keyboard to the formula, so ↵ rolls and "+5" types** (S, table + keys, merged). GM moment: the GM clicks d20 and types +5. On macOS the '+' is dropped and the bare '5' switches the rack to view 5 mid-roll. On Windows, ↵ presses the focused d20 pad again (2d20) and nothing rolls. Change: add one delegated `on:pointerdown` on the key area (pads, adv/dis, ✕, ▶). When the target is a button it calls preventDefault and, unless the caret is already in the formula, focuses the formula (`preventScroll`, caret at the end). `clear()` (Esc/✕) blurs the field so the digits go back to the rack. Edit mode is skipped. Update the one line in design doc §9: the caret still does not move when Augury takes the keyboard, only on a pad press. Files: src/lib/augury/AuguryPanel.svelte (plus the line in docs/roadmap/2026-10-30-augury-design.md). Evidence: PanelHost.svelte rackKeys (shifted keys dropped; bare Digit1-8 switches the view unless `ctx.typing`); AuguryPanel.svelte:476-480 (the HTMLButtonElement guard skips the roll); :737-745/:760 (pads have no focus handling); :295-305 (`clear()` does not blur); en.json:1524 "You can type in the formula too".

3. **In Play, A spends the session player's focused beat, or the live beat, when nothing is under the pointer** (S, table, reworked). GM moment: the scene ends. A GM who drives the player with J/K/P/⇧Space has to take the mouse to mark the beat spent. Change: in Arrangement.svelte `playerKeys`, a bare A (not a repeat) spends `focused ?? liveBeat`, the same target P uses, via `onSpent(beat, !beat.spent)`. The order at the table is A, then ⇧Space. Hover A keeps working because CommandPanel's handler falls through when `path` is null. Change `command_guide_play_desc` to "…under the pointer, or the session player's focused beat". Files: src/lib/command/Arrangement.svelte, messages/en.json. Evidence: CommandPanel.svelte:532-543 (`under ?? (mode==='prep' ? selected : null)`); Arrangement.svelte:70-114 (no A); :127 (the beat menu already shows the A hint); :200-201 (the SpendKey is already on the focused row); en.json:1401.

4. **⌘J jots from any tool (⇧⌘J opens the session note)** (S, table, reworked). GM moment: mid-fight in Foresight, "the chief fled north with the key". ⌘J does nothing there, so the GM has to click into Command to jot and the note gets lost. Change: split the ⌘J/⇧⌘J branch out of CommandPanel `toolKeys` into a global `bindKeys` handler, as LegendLorePanel does with ⌘K. Same gates: a session must be open, and ⌘J also needs Play and no name being typed. It calls `showPanel('command')`, then tick, then `play.focusJot()`. Esc only blurs and does not return to the previous tool. Set the keybindings scopes to 'global' and update keybindings.test.ts if it pins them. Files: src/lib/command/CommandPanel.svelte, src/lib/shell/keybindings.ts, src/lib/shell/keybindings.test.ts. Evidence: CommandPanel.svelte:408-415 and :554 (tool-scoped); ForesightPanel.svelte:834 and AuguryPanel.svelte:475 pass ⌘ chords on; keys.ts:49-62 (global handlers run last); precedent LegendLorePanel.svelte:2295-2311/:2380; PlayView.svelte:580 `focusJot()`. Caveat: covers the main window only.

5. **Shift+F10 opens a search hit's row menu, so Send to Command works from the keyboard** (S, prep). GM moment: the GM walks the results with J/K, finds the rule, and has to right-click to send it. Change: in the search-list branch, ⇧F10 or the ContextMenu key calls `handleResultContextMenu` with a synthetic `{clientX, clientY}` built from the focused row's rect, as `openContextMenuAtFocusedRow` does. Add a `results.contextMenu` row that reuses `m.keys_open_row_menu`. Files: src/lib/legend-lore/LegendLorePanel.svelte, src/lib/shell/keybindings.ts. Evidence: keybindings.ts:251-261 (searchResults has no menu key, unlike :111/:175); LegendLorePanel.svelte:2560-2563 (`fileActionGate` needs `!searchViewOpen`); :2605-2655 (result branch); :2663 (only a mouse caller); :2259-2275 (pattern); ContextMenu.svelte:399-430 (the submenu is already keyboard-navigable).

6. **A sent hit is named after its own section, not the whole heading path** (S, prep). GM moment: a "Fire Drake" hit arrives as "Chapter 5 Bestiary Dragons Fire Drake", sometimes cut at 120 characters, and every [[link]] has to match that name. Change: `sentNote()` names the note after the last `breadcrumbSegments()` segment and falls back to the book title. The full path goes into the cite line ("Dragonbane Monsters › Bestiary › Dragons, pp.40–41") so generic leaves keep their context. Add a multi-segment test fixture. Files: src/lib/legend-lore/sendToCommand.ts, src/lib/legend-lore/breadcrumb.ts, src/lib/legend-lore/sendToCommand.test.ts. Evidence: sendToCommand.ts:38; chunker.py:61 (`" > ".join`); vault.py:52, 658-659 (`>` becomes a space, then `[:120]`); service.py:1143 and near_dup.py:24 already take the leaf with rsplit; sendToCommand.test.ts:9 has a one-segment fixture only.

7. **⌘K finds Legend Lore from any window** (S, keys, reworked). GM moment: Legend Lore is popped out to a second screen, a rules question comes up, and ⌘K does nothing in the main window, while the sheet lists it as live. Change: add `FOCUS_SEARCH_EVENT` and `focusSearch()` to shellState.ts, built like `OPEN_SETTINGS_EVENT`. hostKeys takes an optional search callback. StandaloneFrame (when its panel is not Legend Lore) and PanelHost (when Legend Lore is popped out) call `popOut('legend-lore')` and then `focusSearch()`. LegendLorePanel listens and runs `surface().then(focusAndSelect)`. ⌘1–9, B, ⌘R/S/F are not relayed, and the sheet does not change. Files: src/lib/shell/shellState.ts, src/lib/shell/keys.ts, src/lib/shell/StandaloneFrame.svelte, src/lib/shell/PanelHost.svelte, src/lib/legend-lore/LegendLorePanel.svelte. Evidence: StandaloneFrame.svelte:34; keys.ts:94-111; LegendLorePanel.svelte:2308-2309; PanelHost.svelte:351-361 and :304-307 (the precedent); shellState.ts:51-54; keybindings.ts:84, 278-279. Memory lists "chords dead while LL popped out" as open.

8. **Foresight: ⇧⌫ passes the turn back (◀)** (S, table). GM moment: one ⇧Space too many, or "wait, I wasn't done". Undoing the slip means hunting for the small ◀. Change: add `pass(-1)` on ⇧⌫ before the shiftKey bail. ⌥⇧Space would also need the altKey guard at :828 changed. Register `foresight.previous`, add `+ chordHint('foresight.previous')` to the ◀ title, and add it to the guide and the sheet. Command's ⇧Space has no back chord either; deciding whether Command gets the same pair is worth doing in the same pass. Files: src/lib/foresight/ForesightPanel.svelte, src/lib/shell/keybindings.ts, messages/en.json. Evidence: ForesightPanel.svelte:835-839; :918 vs :939 (only ▶ has a chordHint); keybindings.ts:232; en.json:1589; the design doc 2026-11-03:198-200 lists "◀ has no key" as not yet discussed.

9. **A down embedder reads "Searching…" during a search, and the copy says a search wakes it** (S, firstrun, reworked). GM moment: llama-server crashes at the table, and the pane says "Quit Unseen Servant and open it again" while the query is already restarting the embedder. The GM quits Command's open session for nothing. Change: in SearchResults.svelte, move the `isLoading && results.length === 0` branch above `!embedderRunning`. Reword `lore_results_no_embedder` and `trouble_embedder_fix`: a search starts the embedder again, and quitting is the last step. The health poll stays as it is, which keeps llama-server.log intact. Files: src/lib/legend-lore/SearchResults.svelte, messages/en.json. Evidence: SearchResults.svelte:202-207; embedder.py:166 (`_ready` calls `start_embedder`), :131, :277-290; machinery.ts:50; en.json:527, :200.

10. **Keep the previous run's sidecar.log and llama-server.log** (S, firstrun). GM moment: search breaks, and the GM does what every error says and relaunches. That truncates sidecar.log, and an automatic embedder restart truncates the llama-server crash log, so the bug report is empty. Change: rename the existing file to `*.prev.log` before opening a new one. For sidecar.log, do this after the data-dir lock check. llama-server.log can instead be appended to with a start marker. Remove the "copy it out before reopening" sentence and ask for both files. Files: src-tauri/src/lib.rs, sidecar/legend_lore/embedder.py, messages/en.json. Evidence: lib.rs:543 `File::create` (after the lock check at :536); embedder.py:137 `"w"`, :165-172, :186; en.json:212 and :200.

### Also kept

- **Command's menus take the shared menu keys (↓/J ↑/K →/L ←/H ↵)** (M, vocab, impact 3). ⇧F10 opens the menu, but only Esc works. Port ContextMenu's one-cursor model (`.kb-focused`, `$hoverLive`) into CommandMenu. The cursor steps over pick rows and heading + buttons. This one fix covers Command, Augury and Foresight. Evidence: CommandMenu.svelte:72-77; ContextMenu.svelte:211-300; keybindings.ts:175, 241-245; KeyboardHelpOverlay.svelte:40.
- **A hit sent from Legend Lore joins the armed beat** (M, prep, impact 3). `command_send` and `command_send_image` emit a 'sent' event with the path. CommandPanel calls `setMember(armedBeat, …)` as createNote, copyNote and imagesAdded already do. It does not select the row. Optional toast suffix. Evidence: CommandPanel.svelte:621-622, :719-723, :1084-1088, :138-142; command.rs:1213-1238; images design doc :80.
- **Drop a search hit on a Command track, beat or the Shelf to send it** (M, prep, impact 3). Add a second private MIME plus a stashed SearchResultItem. A drop calls `sendToCommand`, and a drop on a beat awaits `Sent.path` before `addToBeat`. Image and encounter tracks refuse the drop. Works in one window only. Evidence: SearchResults.svelte:158-169, 254-256; dragPayload.ts:19, 52-56; BeatColumn.svelte:176-263; TrackGrid.svelte:401/422; ShelfSidebar.svelte:178.
- **Sidecar startup-failure note names the Sidecar and can be dismissed; the splash says when another copy has the library** (S, firstrun, impact 2). boot.rs shows `DATA_DIR_IN_USE` as the splash detail. `showSidecarFailure` gets `dismissible: true`, and the copy becomes "Sidecar didn't start. See Help → Troubleshooting" with no raw path. Update `trouble_offline_shows` to match. Single-instance already covers most second launches. Evidence: lib.rs:451-453, 536-537; boot.rs:257-264; LegendLorePanel.svelte:742-747; en.json:326, 267, 211.
- **One shared rendered-markdown block (`.prose`) for the inspector snippet, NoteReader and CardFace** (M, vocab, impact 2). It also tokenizes the two stylelint-escaped rgba values (`--bg-cell-empty`, `--bg-zebra`). The reader keeps its italic blockquote, heading scale and missing-link dashes. The card keeps its tighter padding and gains overflow scroll. Evidence: SearchInspector.svelte:439-447; NoteReader.svelte:75, 128-150; CardFace.svelte:373-380.
- **Lift the copied well-and-key recipe into app.css** (S, vocab, impact 1). Reuse LatchKey's `.key-well` name in Augury, Foresight (22px modifier) and BoardTools (column). Disabled stays at 0.35, and the scope-bar and settings dims stay as they are. Evidence: AuguryPanel.svelte:863-905; ForesightPanel.svelte:~1259-1297; BoardTools.svelte:163-208.
- **Folder and source keys brighten on hover instead of turning parchment** (S, vocab, impact 1). Move one `.btn-icon`/`.path-row` primitive into app.css. The CardFace `.source-key` hover brightens toward `--text-inverse`. Check `GameSystemsSettings .add-btn` and `SearchInspector .also-chip` in the same pass. Evidence: LibrarySettings.svelte:606; CommandSettingsPane.svelte:57, 209; CardFace.svelte:295.
- **Game Systems '+' and Foresight column '+' match the menu-heading '+'** (S, vocab, impact 1). The Game Systems key loses its border box and parchment hover. The Foresight '+' gets the grey hover fill and the 0.97 press. No new primitive. Evidence: GameSystemsSettings.svelte:186, 338-356; ForesightPanel.svelte:1002-1008, 1384-1403; CommandMenu.svelte:226-251.

### Removals

1. **Status errors stop raising a [sync] prompt that sync cannot act on** (S, firstrun, reworked into a removal, impact 3). GM moment: with the library drive unplugged, "312 errors [sync]" never goes away. [sync] does nothing, and dismissing it or the 60 s check brings it back. Change: drop the errors conditions and count from `decideSyncAction` and PromptCounts, drop "{count} errors" from `syncPromptMessage`, delete `lore_sync_prompt_errors`, and update the table tests. The "Library folder is no longer accessible" note already reports the drive. Known gap: a deleted subfolder inside a reachable library now shows nothing; a possible follow-up is to let sync drop it. Files: src/lib/legend-lore/syncPolicy.ts, syncMessages.ts, types.ts, syncPolicy.test.ts, messages/en.json. Evidence: syncPolicy.ts:5, 30-36; service.py:1511-1514; router.py:252, 286+; LegendLorePanel.svelte:1405-1419, 3620; syncMessages.ts:78, 100.
2. **Another tool's ⌘S and ⌘N stop landing in Legend Lore** (S, keys, impact 2). GM moment: a save-reflex ⌘S in a Foresight cell, a jot or the Augury formula starts a full index sync mid-session. ⌘N in Command Play pulls Legend Lore forward with a new-collection field. Change: the ⌘S check adds `!(ctx.typing && get(focusPath).tool !== 'legend-lore')`. ⌘N moves to Legend Lore's tool handler, and its scope changes to match (it is already gated by `!ctx.typing`; the bug is only the fall-through from Command Play). Files: src/lib/legend-lore/LegendLorePanel.svelte, src/lib/shell/keybindings.ts. Evidence: LegendLorePanel.svelte:2339, 2358, 3575-3582; keys.ts:57-85; CommandPanel.svelte:440, 472; keybindings.ts:83, 147.
3. **Remove "Spend beats on launch"** (S, kill, impact 2). GM moment: launching a beat to peek at it silently spends it. The setting is hidden, default-off and missing from the guide, and it duplicates A, the spend key and the menu item. Change: remove the Play section, its messages, the Tauri command and api.ts wrapper, and the router.py:744-745 branch. The settings.py field stays, ignored, for one release. Update test_command_routes.py and the command.rs:1555 fixture. This leaves "spending is manual" (design doc :191) as the only behavior. Files: CommandSettingsPane.svelte, api.ts, types.ts, src-tauri/src/command.rs, lib.rs, sidecar/command/router.py, settings.py, messages/en.json. Evidence: settings.py:27; router.py:744-745; CommandSettingsPane.svelte:82-101; en.json:1417-1420.
4. **Remove the Experimental "Spacing-variant expansion" row** (S, kill, impact 2). GM moment: a GM sees a switch whose own eval gate failed, and turning it on makes search worse. Change: delete the fieldset, the `.experimental-*` CSS and three messages. The sidecar flag and the eval harness stay. Optionally force the flag off on load. Files: src/lib/legend-lore/GeneralSettings.svelte, messages/en.json. Evidence: GeneralSettings.svelte:194-211, 312-329; en.json:825-827; spelling.py:7-8.
5. **Remove the "deselect folder" link** (S, kill, impact 2). GM moment: the tooltip promises a Getting Started screen that no longer exists. The click blanks the tree while the index stays on disk and searchable. Change: remove the meta-row, the `onDeselectFolder` prop (including the SettingsModal.svelte:31, 107 pass-through), `handleDeselectFolder` and two messages. Keep `.meta-row` and `.btn-link`. Files: LibrarySettings.svelte, LegendLorePanel.svelte, SettingsModal.svelte, messages/en.json. Evidence: LibrarySettings.svelte:206-218; en.json:669-670; LegendLorePanel.svelte:1454-1463; GettingStartedSteps is mounted only in GuidesPane.svelte:18.
6. **Fold the four "When changes are detected" policy rows into one fixed rule** (S, kill, impact 2). GM moment: Settings → Library asks for silent or ask on four buckets of indexer internals ("Drops chunks", "Embedding work"). Change: delete the fieldset and its 9 messages. Hardcode the current defaults in `decideSyncAction`: disk events apply silently, select/deselect/modify ask. Trim the tests and the legacy syncMode migration line. The check interval stays as the only sync setting. Cost: no auto-index on tick. Files: LibrarySettings.svelte, syncPolicy.ts, syncPolicy.test.ts, types.ts, LegendLorePanel.svelte, messages/en.json. Evidence: LibrarySettings.svelte:28-58, 247-266; types.ts:195-209; syncPolicy.ts:18-28; en.json:588-595, 675-676; LegendLorePanel.svelte:941, 1392.

---

## 3. Cut from kept ideas (can be overruled)

The critics dropped no idea outright, but they trimmed these parts:

- **Esc after ⌘J returns to the previous tool:** it adds a focus-history concept.
- **⌘⌫ removes a Foresight row:** Foresight has no undo.
- **The embedder health check restarts llama-server:** each restart wipes the crash log.
- **Relay ⌘1–9, B and the sheet ranking across windows:** too big for how rarely it matters.
- **`kind: 'in_use'` on the Sidecar failure payload:** not needed.
- **A new PathField component and a disabled state for Command's folder key:** no reason for either.
- **Disabled keys step down the text ramp:** there is no step below `--text-tertiary`.
- **A new shared `.add-key` primitive:** three rarely seen keys do not justify it.
- **Select the new row after a send to the armed beat:** it would take over Command's selection.
