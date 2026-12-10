<script lang="ts">
  // Command (docs/roadmap/2026-10-11-command-design.md). Prep: campaigns as
  // folders, the grid of tracks, the beat launcher for the active session.
  // Play: the session's board and its arrangement (PlayView). Tab switches
  // between them; the note editor serves both. Everything shown is re-read
  // from the sidecar; file state lives in NoteBuffer, which owns the save
  // rules.
  import { onDestroy, onMount, tick, type Snippet } from 'svelte';
  import type { UnlistenFn } from '@tauri-apps/api/event';
  import type { Viewport } from '@xyflow/svelte';
  import { openUrl, revealItemInDir } from '@tauri-apps/plugin-opener';
  import { load } from '@tauri-apps/plugin-store';
  import ActionButton from '../ui/ActionButton.svelte';
  import LatchKey from '../ui/LatchKey.svelte';
  import RenameField from '../ui/RenameField.svelte';
  import { CARET_RIGHT, PLAY } from '../ui/iconPaths';
  import { confirmPrompt } from '../shell/confirmStore';
  import { focusPath, setRegion } from '../shell/focus';
  import { materializeKey } from '../shell/paneFocus';
  import { bindKeys, type KeyContext } from '../shell/keys';
  import { chordHint } from '../shell/keybindings';
  import { appContext, setCampaign, setSession, showPanel } from '../shell/shellState';
  import { hoist } from '../shell/hoist';
  import { parseEnum } from '../shell/storeParsers';
  import { m } from '../paraglide/messages';
  import BeatColumn from './BeatColumn.svelte';
  import CommandMenu from './CommandMenu.svelte';
  import NoteEditor from './NoteEditor.svelte';
  import NoteReader from './NoteReader.svelte';
  import PlayView from './PlayView.svelte';
  import SessionStatus from './SessionStatus.svelte';
  import ShelfSidebar from './ShelfSidebar.svelte';
  import TrackGrid from './TrackGrid.svelte';
  import { commandApi, onLiveChange, onOpenNote, onVaultChange, type PlanEdit, type PlanOp } from './api';
  import { bodyKey } from './board';
  import { columns, isAmbiguous, isNewRowKey, linkableNames, linkedNote, nameParts, type Column } from './columns';
  import { isDeleteChord, jumpEdge } from '../shell/keybindings';
  import { IMAGE, imageSource } from './embeds';
  import { action, choice, divider, heading, keyed, type MenuItem, type OpenMenu } from './menu';
  import { hoverLive } from '../ui/inputModality';
  import { NoteBuffer, type BufferState } from './noteBuffer';
  import { activeSession, beatOrder, memberPaths, planRows, sessionNotePaths, unscheduled, type PlanRow } from './prep';
  import type { BeatEntry, BoardView, CampaignIndex, CommandSettings, CopySource, LiveSet, NoteEntry, TrackKind, VaultEvent } from './types';

  // True while the panel has the keyboard: window-level keys do nothing
  // otherwise (PANELS.md).
  export let active: boolean = true;
  // The host's dock toggle (PANELS.md), drawn at the right of the bar.
  export let windowKey: Snippet | undefined = undefined;
  // The host's slot for this panel in its status bar (PANELS.md).
  export let statusSlot: HTMLElement | null = null;
  // The host's whole space (PANELS.md), asked for by Play's expand key: the
  // board takes it and the bar steps aside.
  export let filled: boolean = false;
  export let onFill: (on: boolean) => void = () => {};

  /** What a rename, move, spend or trash needs of a note or a beat. */
  type Named = { name: string; path: string };

  /** A note's name: its file's, without folders or `.md`. */
  const stem = (path: string) => path.split('/').pop()!.replace(/\.md$/i, '');

  let settings: CommandSettings | null = null;
  let campaigns: string[] = [];
  /** The open campaign: `index` and the buffer both belong to it. */
  let campaign: string | null = null;
  let index: CampaignIndex | null = null;
  let error: string | null = null;
  let menu: OpenMenu | null = null;
  /** A switcher's menu, and whose: its key stays sunk while it is open. */
  let switcher: OpenMenu | null = null;
  let switcherFor: 'campaign' | 'session' | null = null;
  /** The campaign key is the name field: Rename, from either of its menus. */
  let renaming = false;
  /** The campaign key, measured as a rename starts so the field takes
   *  just its width and the session's key doesn't move. */
  let campaignFace: HTMLButtonElement | null = null;
  let renameWidth = 0;
  function startRenaming() {
    renameWidth = campaignFace?.offsetWidth ?? 0;
    renaming = true;
  }
  /** The open note's title is its name field. */
  let renamingOpen = false;
  let mounted = false;
  let unlisten: Promise<UnlistenFn> | null = null;
  let unlistenLive: Promise<UnlistenFn> | null = null;
  let unlistenOpen: Promise<UnlistenFn> | null = null;

  /** Which view this panel shows, kept across launches as Legend Lore's
   *  tree or systems view is. */
  let mode: 'prep' | 'play' = 'prep';
  /** The open campaign's live set (design §6.2), newest by `seq`. */
  let live: LiveSet | null = null;
  let play: PlayView | undefined;
  /** The shelf sidebar in Prep (design §3.6), open until the GM hides it. */
  let shelfOpen = true;
  /** The beat column in Prep, the same. */
  let beatsOpen = true;
  /** The session player's list in Play, folded from its plate: kept here so
   *  it stays folded across Tab. */
  let playerOpen = true;
  /** Play's card tray, folded from its plate, the same. */
  let trayOpen = true;
  /** Where each session's board was left in Play, so Tab back to Play finds
   *  it as it was, for the sitting. */
  const boardViews = new Map<string, Viewport>();
  /** What Play's note cards show, the same, so Tab back to Play doesn't
   *  read every note again. A change on disk drops it (onVault). */
  const noteBodies = new Map<string, string>();
  /** Each session's board as Play last drew it, the same. */
  const boards = new Map<string, BoardView>();

  /** The row clicked last, a note's or a beat's: what R renames. A note's
   *  wears Legend Lore's focus ring. */
  let selected: string | null = null;
  /** Prep's three lists are its regions (focus.ts): the one the selection
   *  is in, or the one last clicked into, answers the arrows. Each keeps
   *  the row the selection last stood on, so ⌘⌥←/→ and the first arrow
   *  into a list land where it was left, as Legend Lore's panes do. */
  type Region = 'shelf' | 'grid' | 'beats';
  let region: Region = 'grid';
  const remembered: Record<Region, string | null> = { shelf: null, grid: null, beats: null };
  $: if (selected) remembered[region] = selected;
  // Play is one region to the path; Prep reports the list.
  $: setRegion('command', mode === 'play' ? 'play' : region);
  /** The panel's element: A takes the row under the pointer inside it. */
  let root: HTMLElement | undefined;
  /** False from a spend by A until the pointer moves again. A key hands
   *  hover to the keyboard before any handler sees it (inputModality), so
   *  A can't ask $hoverLive itself. */
  let pointed = true;
  $: if ($hoverLive) pointed = true;
  /** The focused beat (design §5.1, beat states): ringed, its notes lit
   *  across the tracks, until it's clicked again, another is, or Esc.
   *  Selecting or opening a note leaves it, so its notes can be read one
   *  by one. */
  let focusedBeat: string | null = null;
  /** The focused beat is armed: a click on a note puts it in the beat or
   *  takes it out. A flag on the focus, never a beat of its own. */
  let armed = false;
  $: armedBeat = armed ? focusedBeat : null;

  let editor: NoteEditor | undefined;
  /** The lists a selected row is in, for R. */
  let grid: TrackGrid | undefined;
  let shelf: ShelfSidebar | undefined;
  let beats: BeatColumn | undefined;
  let bufState: BufferState = { path: null, status: 'empty', error: null };
  // A note just opened takes the caret to the top; a reload keeps it.
  let freshOpen = false;

  /** The open note read rendered rather than edited (⌘E, Obsidian's
   *  reading view). It stays with the window as notes open, as a tab keeps
   *  its mode in Obsidian. */
  let reading = false;
  /** The editor's text, for the reader: what's loaded, then every edit. */
  let noteText = '';
  /** The image open in the inspector (images design §4): shown there, not
   *  read into the note buffer, which holds a note's text. */
  let openImage: string | null = null;
  /** The webview couldn't load it: gone meanwhile, or outside the
   *  campaigns folder. */
  let imageFailed = false;
  $: openImage, (imageFailed = false);

  // Later than any call an earlier load of this window made.
  let holdSeq = Date.now();
  const buffer = new NoteBuffer(
    {
      read: (path) => commandApi.readNote(campaign!, path),
      save: (path, content, baseHash) => commandApi.saveNote(campaign!, path, content, baseHash),
      // Best effort: the editor's own save is what the GM is told about.
      hold: (pending) =>
        void commandApi.holdNote(++holdSeq, pending && campaign ? { campaign, ...pending } : null).catch(() => {}),
    },
    (state) => (bufState = state),
    (content) => {
      noteText = content;
      editor?.setContent(content, !freshOpen);
      freshOpen = false;
    },
  );

  // Named by Command and not yet by the GM: the sidecar's rule
  // (vault.is_untitled). Command opens on one, and leaving it blank removes it.
  $: untitled = !!campaign && /^Untitled(?: [1-9][0-9]*)?$/.test(campaign);
  $: sunk = menu && menu === switcher ? switcherFor : null;
  $: cols = index ? columns(index) : ([] as Column[]);
  /** What the inspector shows: the open image, else the open note. */
  $: shown = openImage ?? bufState.path;
  $: inspecting = openImage !== null || bufState.status !== 'empty';
  $: openEntry = index?.notes.find((n) => n.path === shown) ?? null;
  /** Where notes' embedded images load from (#407): made again only when
   *  the campaign's images change, as a string compares, since a new one
   *  has every Play card read its Markdown again. */
  $: imageList = JSON.stringify(index?.images ?? []);
  $: images = imageSource(settings?.root ?? null, campaign ?? '', JSON.parse(imageList));
  $: openName = openEntry?.name ?? (shown ? stem(shown) : '');
  // An image renames when a track or the shelf holds it, and only its stem.
  $: renamable = openImage !== null ? !!openEntry : bufState.status !== 'conflict' && bufState.status !== 'unreadable';
  $: session = index ? activeSession(index, $appContext.session) : null;
  // Only the board fills: with the bar gone, nothing else could hand the
  // space back, so Prep, or a Play with no board, lets go of it.
  $: showsBoard = mode === 'play' && !!session && !!campaign;
  $: expanded = filled && showsBoard;
  $: if (filled && !showsBoard) onFill(false);
  $: rows = index ? planRows(index, session) : [];
  $: spare = index ? unscheduled(index, session, true) : [];
  $: beatAt = (path: string | null) => index?.beats.find((b) => b.path === path) ?? null;
  $: members = memberPaths(beatAt(focusedBeat));
  $: inSession = index ? sessionNotePaths(index, session) : new Set<string>();
  // A note or beat that left (renamed, moved, trashed) can't stay selected,
  // nor a beat focused or armed.
  $: if (index && selected && !isNewRowKey(selected) && !beatAt(selected) && !index.notes.some((n) => n.path === selected)) selected = null;
  $: if (index && focusedBeat && !beatAt(focusedBeat)) focusBeat(null);

  // -- running things -----------------------------------------------------

  // One job at a time: campaign switches, refreshes and actions all touch
  // `campaign`, `index` and the buffer, and must not interleave.
  let queue: Promise<void> = Promise.resolve();
  function run(job: () => Promise<void>): Promise<void> {
    queue = queue.then(async () => {
      try {
        await job();
      } catch (e) {
        error = String(e);
      }
    });
    return queue;
  }

  /** As run, for a rename field, which shows a refusal itself: resolves its
   *  reason, or null when the job went through, and leaves the error line
   *  alone. */
  function attempt(job: () => Promise<void>): Promise<string | null> {
    let refusal: string | null = null;
    queue = queue.then(async () => {
      try {
        await job();
      } catch (e) {
        refusal = String(e);
      }
    });
    return queue.then(() => refusal);
  }

  async function loadRoot() {
    settings = await commandApi.getSettings();
    campaigns = settings.root ? await commandApi.listCampaigns() : [];
  }

  async function loadMode() {
    try {
      const store = await load('settings.json');
      mode = parseEnum(await store.get('commandMode'), ['prep', 'play'] as const) ?? mode;
    } catch (e) {
      console.log('Could not load commandMode:', e);
    }
  }

  async function setMode(next: 'prep' | 'play') {
    mode = next;
    try {
      const store = await load('settings.json');
      await store.set('commandMode', next);
      await store.save();
    } catch (e) {
      console.log('Could not persist commandMode:', e);
    }
  }

  /** Whether the open note can go: its text is on disk, or it couldn't be
   *  saved (the sidecar is down, the file changed or went away) and the GM
   *  gives it up. Asked before anything opens or closes over it. */
  async function mayLeaveNote(): Promise<boolean> {
    if (await buffer.flush()) return true;
    return confirmPrompt.request({
      title: m.command_panel_discard_title(),
      rows: [{ label: m.command_panel_kind_note(), value: openName }],
      message: m.command_panel_discard_message(),
      confirmLabel: m.command_panel_discard(),
      danger: true,
    });
  }

  /** Callers ask `mayLeaveNote` first, unless the campaign itself is gone. */
  async function leaveCampaign() {
    await buffer.close(true);
    openImage = null;
    campaign = null;
    index = null;
    live = null;
    selected = null;
    focusBeat(null);
  }

  /** A live set snapshot, from an answer or the event relay: kept if it's
   *  this campaign's and newer than the one held. */
  function applyLive(next: LiveSet) {
    if (next.campaign !== campaign) return;
    if (live && live.campaign === next.campaign && next.seq <= live.seq) return;
    live = next;
  }

  async function loadLive() {
    if (!campaign) return;
    live = null;
    applyLive(await commandApi.getLive(campaign));
  }

  /** Point the workstation's session at one of this campaign's: the one
   *  already chosen if it's here, else the latest. */
  async function settleSession() {
    if (!index) return;
    const wantedSession = activeSession(index, $appContext.session)?.name ?? null;
    if (wantedSession !== $appContext.session) await setSession(wantedSession);
  }

  async function enterCampaign(name: string | null) {
    if (name === campaign && index) return;
    // The GM keeps a note that can't be saved: the workstation goes back
    // to its campaign, in every window.
    if (campaign && name !== campaign && campaigns.includes(campaign) && !(await mayLeaveNote())) {
      await setCampaign(campaign);
      return;
    }
    await leaveCampaign();
    if (name && campaigns.includes(name)) {
      index = await commandApi.getCampaign(name);
      campaign = name;
      await loadLive();
      await settleSession();
    }
  }

  async function refreshIndex() {
    if (!campaign) return;
    try {
      index = await commandApi.getCampaign(campaign);
      editor?.refreshLinks();
      await settleSession();
    } catch {
      await refreshAll();
    }
  }

  async function refreshAll() {
    await loadRoot();
    if (campaign && !campaigns.includes(campaign)) await leaveCampaign();
    else if (campaign) {
      index = await commandApi.getCampaign(campaign);
      editor?.refreshLinks();
      await buffer.diskChanged();
      await loadLive();
      await settleSession();
    }
    await enterCampaign($appContext.campaign);
  }

  // Follow the workstation's active campaign, in every window.
  $: wanted = $appContext.campaign;
  $: if (mounted) run(() => enterCampaign(wanted));

  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  function onVault(event: VaultEvent) {
    if (event.campaign === null) {
      noteBodies.clear();
      run(refreshAll);
      return;
    }
    // Any campaign's: what was read of one is kept while another is open.
    for (const path of event.paths) noteBodies.delete(bodyKey(event.campaign, path));
    if (event.campaign !== campaign) return;
    if (bufState.path && event.paths.includes(bufState.path)) void buffer.diskChanged();
    play?.diskChanged(event.paths);
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => run(refreshIndex), 120);
    // Something live may be gone: reading the set again lets go of it.
    const held = live ? [live.beat, ...live.notes] : [];
    if (event.paths.some((p) => held.includes(p))) run(async () => applyLive(await commandApi.getLive(campaign!)));
  }

  /** Before Command rewrites a note's frontmatter, save what the editor
   *  holds for it, so the rewrite lands on it instead of conflicting. */
  async function settle(path: string) {
    if (bufState.path === path) await buffer.flush();
  }

  // The tool's own keys, dispatched while it has the keyboard (keys.ts),
  // which also stands down for a dialog.
  function toolKeys(e: KeyboardEvent, ctx: KeyContext): boolean {
    if (menu || ctx.menu) return false;
    const target = e.target as HTMLElement | null;
    // ⌘E: read the open note or edit it, as Obsidian's, from the editor
    // too, but not while a name is typed.
    if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'e' && bufState.status !== 'empty') {
      if (target?.closest('input, textarea')) return false;
      toggleReading();
      return true;
    }
    const mod = e.metaKey || e.ctrlKey;
    const key = e.key.toLowerCase();
    // Esc in the note editor hands the keys back to the lists, the note
    // kept open, as Esc leaves Legend Lore's search bar for its rows. Not
    // when the editor took it for itself (a selection simplified).
    if (e.key === 'Escape' && ctx.editor && !e.defaultPrevented) {
      (document.activeElement as HTMLElement | null)?.blur?.();
      return true;
    }
    if (ctx.typing) return false;
    // The selection, as the lists keep it: a note, a beat, or one of their
    // empty rows (a new-row key), which R names a new note or beat in.
    const bare = !mod && !e.altKey && !e.shiftKey;
    const selectedNote = index?.notes.find((n) => n.path === selected);
    const selectedBeat = beatAt(selected);
    const entry = selectedNote ?? selectedBeat;
    // ⌘T, ⇧⌘T: insert a note or an image track, as Live inserts an audio
    // or a MIDI one, after the selected note's track.
    if (mod && !e.altKey && key === 't' && mode === 'prep' && index) {
      const track = index.notes.find((n) => n.path === selected)?.track ?? null;
      grid?.insertTrack(e.shiftKey ? 'image' : 'note', track && index.tracks.includes(track) ? track : null);
      return true;
    }
    // The list grammar on the selection (keybindings audit §4), in Prep,
    // where the lists are: the keys the tree's rows answer.
    if (mode === 'prep' && index) {
      // ⌘⌥←/→ walk the regions; ↑/↓ are nobody's here, so the host
      // crosses the rail on them.
      if (mod && e.altKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
        return stepRegion(e.key === 'ArrowRight' ? 1 : -1);
      }
      // Home/End (⌥↑/↓ on a Mac) jump to the region's ends, ahead of the
      // plain arrows that would otherwise swallow the ⌥ ones.
      const edge = jumpEdge(e);
      if (edge) {
        const cols = columnsOf(region);
        const rows = cols.find((c) => selected !== null && c.includes(selected)) ?? cols.find((c) => c.length);
        if (rows?.length) land(region, rows[edge === 'first' ? 0 : rows.length - 1]);
        return true;
      }
      // ↓/↑ and J/K step the region's rows; →/← and L/H step the grid's
      // tracks. The vi letters are free here: the board's H and L are
      // Play's.
      if (bare && (e.key === 'ArrowDown' || key === 'j')) return stepSelection(1);
      if (bare && (e.key === 'ArrowUp' || key === 'k')) return stepSelection(-1);
      if (bare && (e.key === 'ArrowRight' || key === 'l')) return stepAcross(1);
      if (bare && (e.key === 'ArrowLeft' || key === 'h')) return stepAcross(-1);
      // ↵ / ⌘O open the selection in the inspector, as a double-click does.
      // Not ↵ on a real button, which keeps its own activation.
      if (entry && ((e.key === 'Enter' && bare && !target?.closest('button, a[href]')) || (mod && !e.altKey && !e.shiftKey && key === 'o'))) {
        openPath(entry.path);
        return true;
      }
      // ⌘N: a note named in the selected note's track's empty row — on the
      // shelf when the shelf's row, a beat, or nothing is selected — or in
      // the selected empty row itself. ⇧⌘N: a beat, armed, named in the
      // plan's. Both as Legend Lore's ⌘N makes a collection ready to name.
      if (mod && !e.altKey && key === 'n') {
        if (e.shiftKey) beats?.create();
        else if (selected && isNewRowKey(selected)) for (const list of [grid, shelf]) list?.rename(selected);
        else if (selectedNote?.track && index.tracks.includes(selectedNote.track)) grid?.create(selectedNote.track);
        else shelf?.create();
        return true;
      }
      // E arms the selected beat, or disarms it, as it arms a collection.
      if (bare && key === 'e' && selectedBeat) {
        if (!e.repeat) armBeat(selectedBeat);
        return true;
      }
      // X puts the selected note in the armed beat, or takes it out, as a
      // click on it does while the beat is armed.
      if (bare && key === 'x' && selectedNote && armedBeat) {
        if (!e.repeat) toggleMember(selectedNote);
        return true;
      }
      // ⌘⌫: the selection to the Trash, behind the confirm, as a row's is.
      if (isDeleteChord(e) && entry) {
        trashNote(entry, selectedBeat ? m.command_panel_kind_beat() : m.command_panel_kind_note());
        return true;
      }
      // ⇧F10 / Menu: the selection's menu, from whichever list shows it.
      if ((e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) && selected) {
        for (const list of [grid, shelf, beats]) if (list?.menuFor(selected)) return true;
        return false;
      }
    }
    // Tab: Prep ⇄ Play, Live's key for its two views, as Legend Lore's
    // tree ⇄ systems. ⇧Tab too: with two views, direction means nothing.
    if (e.key === 'Tab' && !e.metaKey && !e.ctrlKey && !e.altKey && index) {
      void setMode(mode === 'prep' ? 'play' : 'prep');
      return true;
    }
    // ⌘B: the view's sidebars, as it is Legend Lore's collections one —
    // the shelf in Prep; in Play the session player and the card tray
    // together, folded if either shows, else both unfolded.
    if (mod && !e.altKey && !e.shiftKey && key === 'b' && index) {
      if (mode === 'prep') shelfOpen = !shelfOpen;
      else {
        const open = !(playerOpen || trayOpen);
        playerOpen = open;
        trayOpen = open;
      }
      return true;
    }
    // R: the selected row is renamed where it stands, as Legend Lore's R
    // renames the focused one. Kept from the field it opens, or the R types
    // over the name.
    if (key === 'r' && bare && !e.isComposing && selected && mode === 'prep') {
      if (!e.repeat) for (const list of [grid, shelf, beats]) list?.rename(selected);
      return true;
    }
    // A: the note or beat under the pointer, a row or a card, is spent or
    // unspent, as Legend Lore's A shelves a collection. After one, the next
    // waits for the pointer to move: a spent note leaves its rows, and the
    // one sliding under the pointer isn't the one pointed at. With the
    // keyboard driving (hover dark), or nothing under the pointer, it's the
    // selection's, in Prep, where the selection shows.
    if (key === 'a' && bare && !e.isComposing && index) {
      const under = $hoverLive ? pathUnderPointer() : null;
      const path = under ?? (mode === 'prep' ? selected : null);
      const note = index.notes.find((n) => n.path === path) ?? index.beats.find((b) => b.path === path);
      if (note && !('type' in note && note.type === 'image')) {
        if (e.repeat || (under && !pointed)) return true;
        if (under) pointed = false;
        setSpent(note, !note.spent);
        return true;
      }
    }
    // Esc undoes the louder thing first, as in Legend Lore: the arm, then
    // the focused beat, then the selection. Prep's: Play has no arm.
    if (e.key === 'Escape' && mode === 'prep') {
      if (armed) armed = false;
      else if (focusedBeat) focusBeat(null);
      else if (selected) selected = null;
      else return false;
      return true;
    }
    return false;
  }
  const unbindKeys = bindKeys(toolKeys, { tool: 'command' });

  // ⇧⌘J: the session note in the inspector. ⌘J: the jot bar itself, in
  // Play, from the editor too, but not from a name or a cell being typed.
  // Both from whichever tool has the keyboard, as Legend Lore's ⌘K: a line
  // heard mid-fight in Foresight goes down without a trip to Command.
  // Command comes forward first, so the jot is seen.
  function jotKeys(e: KeyboardEvent): boolean {
    if (!(e.metaKey || e.ctrlKey) || e.altKey || e.key.toLowerCase() !== 'j' || !session) return false;
    const path = session.path;
    if (e.shiftKey) {
      showPanel('command');
      void tick().then(() => openPath(path));
      return true;
    }
    if (mode !== 'play' || (e.target as HTMLElement | null)?.closest('input, textarea')) return false;
    showPanel('command');
    void tick().then(() => play?.focusJot());
    return true;
  }
  const unbindJotKeys = bindKeys(jotKeys);

  onMount(() => {
    unlisten = onVaultChange(onVault);
    unlistenLive = onLiveChange(applyLive);
    unlistenOpen = onOpenNote((at) => {
      if (at.campaign === campaign) openPath(at.path);
    });
    // The view first, so a campaign reopened in Play doesn't flash Prep.
    run(async () => {
      await loadMode();
      await loadRoot();
    }).then(() => (mounted = true));
  });

  onDestroy(() => {
    unbindKeys();
    unbindJotKeys();
    if (refreshTimer) clearTimeout(refreshTimer);
    void unlisten?.then((stop) => stop());
    void unlistenLive?.then((stop) => stop());
    void unlistenOpen?.then((stop) => stop());
    void buffer.close(true);
  });

  // -- paths --------------------------------------------------------------

  function absolute(rel?: string): string {
    return [settings!.root, campaign, rel].filter(Boolean).join('/');
  }

  function reveal(rel?: string) {
    revealItemInDir(absolute(rel)).catch((e) => (error = String(e)));
  }

  // -- notes --------------------------------------------------------------

  function openPath(path: string) {
    if (path === shown) return;
    run(async () => {
      if (!(await mayLeaveNote())) return;
      if (IMAGE.test(path)) {
        await buffer.close(true);
        openImage = path;
        return;
      }
      openImage = null;
      freshOpen = true;
      await buffer.open(path, true);
    });
  }

  /** *Open in Foresight*: Foresight may be in its own window. */
  function openEncounter(note: NoteEntry) {
    run(() => commandApi.openEncounter(campaign!, note.path));
  }

  /** `[close]`: the note, saved first, or the image. */
  async function closeInspector() {
    if (!(await mayLeaveNote())) return;
    openImage = null;
    await buffer.close(true);
  }

  function createNote(folder: string, name: string) {
    run(async () => {
      if (!(await mayLeaveNote())) return;
      const path = await commandApi.createNote(campaign!, folder, name);
      // A note started while a beat is armed lands in it.
      if (armedBeat) await commandApi.setMember(campaign!, armedBeat, path, true);
      await refreshIndex();
      selected = path;
      openImage = null;
      freshOpen = true;
      await buffer.open(path, true);
      // A new note is empty: there's nothing to read yet.
      reading = false;
      await tick();
      editor?.focus();
    });
  }

  /** Back to editing puts the caret in the text, as Obsidian does. */
  function toggleReading() {
    reading = !reading;
    if (!reading) void tick().then(() => editor?.focus());
  }

  function followLink(target: string) {
    const note = index && linkedNote(index, target);
    if (note) {
      openPath(note.path);
      return;
    }
    const name = target.split('/').pop() ?? '';
    const track = openEntry?.track && index?.tracks.includes(openEntry.track) ? openEntry.track : cols[0]?.track;
    if (!track || !name) return;
    run(async () => {
      const create = await confirmPrompt.request({
        title: m.command_panel_new_note_title(),
        message: m.command_panel_new_note_message({ name, track }),
        confirmLabel: m.command_panel_create(),
      });
      if (create) createNote(track, name);
    });
  }

  /** Any note: a track's, the shelf's, a beat, a session. The sidecar
   *  rewrites links to it and moves a session's board along. The workstation
   *  holds the active session by name, so renaming that one points it at the
   *  new name, or the index would fall back to the latest session. */
  function renameNote(note: Named, name: string): Promise<string | null> {
    const isSession = note.path === session?.path;
    return attempt(async () => {
      // A selected row or armed beat is pointed at its new path only once
      // the index holds it: before that, the guard on one that left clears it.
      const wasSelected = selected === note.path;
      const wasFocused = focusedBeat === note.path;
      const wasArmed = armedBeat === note.path;
      const isOpen = note.path === bufState.path;
      if (isOpen) await buffer.flush();
      const moved = await commandApi.renameNote(campaign!, note.path, name);
      if (isOpen) await buffer.retarget(moved.path);
      if (note.path === openImage) openImage = moved.path;
      if (isSession) await setSession(stem(moved.path));
      await refreshIndex();
      if (wasSelected) selected = moved.path;
      if (wasFocused) focusBeat(moved.path, wasArmed);
    });
  }

  /** A note moved to a track or a group's folder, where it goes first.
   *  Dropped between rows there, `order` is that folder's notes with it in
   *  place, saved with the move so its refresh already shows it there. */
  function moveNote(note: NoteEntry, folder: string, order?: string[]) {
    run(async () => {
      const isOpen = note.path === bufState.path;
      const wasSelected = selected === note.path;
      if (isOpen) await buffer.flush();
      const moved = await commandApi.moveNote(campaign!, note.path, folder, order);
      if (isOpen) await buffer.retarget(moved.path);
      if (note.path === openImage) openImage = moved.path;
      await refreshIndex();
      if (wasSelected) selected = moved.path;
    });
  }

  function trashNote(note: Named, kind = m.command_panel_kind_note()) {
    run(async () => {
      const confirmed = await confirmPrompt.request({
        title: m.command_panel_move_to_trash(),
        rows: [{ label: kind, value: note.name }],
        message: m.command_panel_trash_note_message(),
        confirmLabel: m.command_panel_move_to_trash(),
        danger: true,
      });
      if (!confirmed) return;
      if (note.path === bufState.path) await buffer.close(true);
      if (note.path === openImage) openImage = null;
      await commandApi.trash(campaign!, note.path);
      await refreshIndex();
    });
  }

  /** Spending from Play is logged in the session; from Prep it isn't. */
  /** Another campaign's note, or a place's, copied onto this shelf — and
   *  into the armed beat, if there is one, as a note started then would be. */
  function copyNote(from: CopySource, note: NoteEntry) {
    run(async () => {
      const path = await commandApi.copyNote(campaign!, from, note.path);
      if (armedBeat) await commandApi.setMember(campaign!, armedBeat, path, true);
      await refreshIndex();
    });
  }

  /** A folder for the shelf to copy from, from the native picker: its
   *  path, or null when the GM cancels or it's refused. */
  async function addPlace(): Promise<string | null> {
    let added: string | null = null;
    await run(async () => {
      added = await commandApi.addPlace();
      if (added) settings = await commandApi.getSettings();
    });
    return added;
  }

  function forgetPlace(path: string) {
    run(async () => {
      settings = await commandApi.forgetPlace(path);
    });
  }

  /** The note or beat the row or card under the pointer stands for: its
   *  data-path, inside this panel. */
  function pathUnderPointer(): string | null {
    const under = [...document.querySelectorAll(':hover')].pop();
    const row = under?.closest<HTMLElement>('[data-path]');
    return row && root?.contains(row) ? (row.dataset.path ?? null) : null;
  }

  function setSpent(note: Named, spent: boolean) {
    run(async () => {
      await settle(note.path);
      await commandApi.setSpent(campaign!, note.path, spent);
      await refreshIndex();
    });
  }

  /** A line jotted in Play, at the end of the session note's own text.
   *  Resolves whether it was written, so the jot bar can keep a refused one. */
  async function jot(text: string): Promise<boolean> {
    const path = session!.path;
    let written = false;
    await run(async () => {
      await settle(path);
      await commandApi.jot(campaign!, path, text);
      written = true;
    });
    return written;
  }

  // -- beats --------------------------------------------------------------

  /** A click in Prep on anything but a row — empty space, a plate, a ghost
   *  row — drops the selection, as in Legend Lore's panels. Not in a field,
   *  a menu, or the editor, where the open note is worked on. */
  function releaseSelection(e: MouseEvent) {
    if (mode !== 'prep') return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('[data-row], input, [role="menu"], .inspector')) return;
    // The list clicked into answers the arrows, as a Legend Lore pane's
    // chrome hands it the keyboard without ringing a row.
    const at = target?.closest<HTMLElement>('[data-region]')?.dataset.region;
    if (at === 'shelf' || at === 'grid' || at === 'beats') region = at;
    selected = null;
  }

  /** Hiding the beat column disarms, as closing Legend Lore's collections
   *  panel does: a click on a note mustn't file into a beat out of sight.
   *  The lit beat lets go too, or its notes would stay lit unexplained. */
  function toggleBeats() {
    beatsOpen = !beatsOpen;
    if (beatsOpen) return;
    focusBeat(null);
    if (beatAt(selected)) selected = null;
  }

  /** The one way the focus moves: focusing another beat, or none, disarms. */
  function focusBeat(path: string | null, arm = false) {
    focusedBeat = path;
    armed = !!path && arm;
  }

  /** A row picked in a list: the selection, and the list the arrows
   *  answer to. */
  function select(at: Region, key: string) {
    region = at;
    selected = key;
  }

  /** A click on a beat focuses it; on the focused beat, it lets go. */
  function selectBeat(beat: BeatEntry) {
    select('beats', beat.path);
    focusBeat(focusedBeat === beat.path ? null : beat.path);
  }

  /** A right-click focuses without letting go, so the menu and the keys
   *  act on the beat it shows. An armed beat stays armed. */
  function focusOn(beat: BeatEntry) {
    select('beats', beat.path);
    if (focusedBeat !== beat.path) focusBeat(beat.path);
  }

  function armBeat(beat: BeatEntry) {
    // Disarming keeps the focus. Arming focuses, as in Legend Lore; the
    // editor waits for a double-click.
    if (armedBeat === beat.path) armed = false;
    else {
      select('beats', beat.path);
      focusBeat(beat.path, true);
    }
  }

  /** The lists' rows in their rendered order, for the arrows: the grid's
   *  as columns, the others as one column. */
  function columnsOf(at: Region): string[][] {
    if (at === 'shelf') return shelfOpen ? [shelf?.order() ?? []] : [];
    if (at === 'beats') return [beats?.order() ?? []];
    return grid?.orders() ?? [];
  }

  /** Prep's regions in their order across the window: the shelf when it's
   *  showing, the grid, the beats. */
  function regions(): Region[] {
    return shelfOpen ? ['shelf', 'grid', 'beats'] : ['grid', 'beats'];
  }

  /** The selection moved by a key: picked, then brought into view. */
  function land(at: Region, key: string) {
    select(at, key);
    void tick().then(() => root?.querySelector(`[data-path="${CSS.escape(key)}"]`)?.scrollIntoView({ block: 'nearest' }));
  }

  /** ↓/↑ in the region: a step, clamped at the ends as the tree's is;
   *  with no selection in it, the first arrow lands on the row left there,
   *  else at the end it's heading away from (paneFocus.ts). */
  function stepSelection(delta: 1 | -1): boolean {
    const cols = columnsOf(region);
    const col = cols.find((c) => selected !== null && c.includes(selected)) ?? null;
    if (col) {
      const at = col.indexOf(selected!);
      const next = col[Math.max(0, Math.min(col.length - 1, at + delta))];
      if (next !== selected) land(region, next);
      return true;
    }
    const first = cols.find((c) => c.length);
    if (!first) return false;
    const key = materializeKey(first, remembered[region], delta);
    if (key) land(region, key);
    return true;
  }

  /** →/← in the grid: the same row in the next or previous track, the
   *  last when it has fewer, as Live's session view steps across clips. */
  function stepAcross(delta: 1 | -1): boolean {
    if (region !== 'grid' || !selected) return false;
    const cols = columnsOf('grid');
    const c = cols.findIndex((col) => col.includes(selected!));
    if (c < 0) return false;
    const to = cols[c + delta];
    if (!to?.length) return true;
    land('grid', to[Math.min(to.length - 1, cols[c].indexOf(selected))]);
    return true;
  }

  /** ⌘⌥←/→: the next region across, landing on the row the selection
   *  last stood on there, else its first. False at the ends, where the
   *  chord is the host's, which crosses the rail (PanelHost). */
  function stepRegion(delta: 1 | -1): boolean {
    const all = regions();
    const to = all[all.indexOf(region) + delta];
    if (!to) return false;
    const rows = columnsOf(to).flat();
    if (!rows.length) {
      region = to;
      return true;
    }
    land(to, materializeKey(rows, remembered[to], 1)!);
    return true;
  }

  function toggleMember(note: NoteEntry) {
    const beat = armedBeat;
    if (!beat) return;
    run(async () => {
      await settle(beat);
      await commandApi.setMember(campaign!, beat, note.path, !memberPaths(beatAt(beat)).has(note.path));
      await refreshIndex();
    });
  }

  /** Prep doesn't launch (design §5.1), but the live beat's ■ stops the
   *  set wherever it shows. */
  function stopLive() {
    run(async () => applyLive(await commandApi.stop(campaign!)));
  }

  /** The beats outside the plan, dragged into a new order. The list takes
   *  it at once, then the campaign keeps it (.unseen/command.json). */
  function orderBeats(visible: string[]) {
    if (!index) return;
    const order = beatOrder(index, visible);
    const rank = new Map(order.map((name, i) => [name, i]));
    index = { ...index, beats: [...index.beats].sort((a, b) => (rank.get(a.name) ?? 0) - (rank.get(b.name) ?? 0)) };
    run(async () => {
      await commandApi.orderBeats(campaign!, order);
      await refreshIndex();
    });
  }

  /** A note dropped on a beat joins it, as a book dropped on a collection. */
  function addToBeat(beat: BeatEntry, path: string) {
    run(async () => {
      await settle(beat.path);
      await commandApi.setMember(campaign!, beat.path, path, true);
      await refreshIndex();
    });
  }

  /** A new beat lands armed and selected, as a new collection does, and
   *  opens nothing: a double-click opens it. */
  function landBeat(path: string) {
    selected = path;
    focusBeat(path, true);
  }

  function createBeat(name: string, notes: string[] = []) {
    run(async () => {
      const path = await commandApi.createBeat(campaign!, name, notes, session?.path ?? null);
      await refreshIndex();
      landBeat(path);
    });
  }

  /** A plan entry naming a beat nobody has written yet: write it. */
  function writeBeat(row: PlanRow) {
    run(async () => {
      const path = await commandApi.createBeat(campaign!, row.link, [], null);
      await refreshIndex();
      landBeat(path);
    });
  }

  function editPlan(op: PlanOp, edit: PlanEdit) {
    const target = session;
    if (!target) return;
    run(async () => {
      await settle(target.path);
      try {
        await commandApi.editPlan(campaign!, target.path, op, edit);
      } finally {
        await refreshIndex();
      }
    });
  }

  // -- sessions -----------------------------------------------------------

  function newSession() {
    run(async () => {
      const made = await commandApi.createSession(campaign!);
      await setSession(made.name);
      await refreshIndex();
    });
  }

  function trashSession() {
    const target = session;
    if (!target) return;
    run(async () => {
      const confirmed = await confirmPrompt.request({
        title: m.command_panel_move_to_trash(),
        rows: [
          { label: m.command_panel_kind_session(), value: target.name },
          { label: m.command_panel_kind_beats(), value: String(target.beats.length), to: m.command_panel_to_kept(), unchanged: true },
        ],
        message: m.command_panel_trash_session_message(),
        confirmLabel: m.command_panel_move_to_trash(),
        danger: true,
      });
      if (!confirmed) return;
      if (bufState.path === target.path) await buffer.close(true);
      await commandApi.trash(campaign!, target.path);
      // Its board goes with it; a session never arranged has none.
      await commandApi.trash(campaign!, target.path.replace(/\.md$/i, '.canvas')).catch(() => {});
      await setSession(null);
      await refreshIndex();
    });
  }

  function sessionMenu(e: MouseEvent) {
    const others = [...(index?.sessions ?? [])].reverse().filter((s) => s.path !== session?.path);
    dropMenu(e, 'session', [
      ...(others.length
        ? [heading(m.command_panel_sessions_heading()), ...others.map((s) => action(s.date ? `${s.name} · ${s.date}` : s.name, () => run(() => setSession(s.name)))), divider]
        : []),
      action(m.command_panel_new_session(), newSession),
      ...(session
        ? [
            keyed(m.command_panel_edit_session_note(), 'command.sessionNote', () => openPath(session!.path)),
            action(m.command_panel_show_in_finder(), () => reveal(session!.path)),
            divider,
            action(m.command_panel_move_to_trash(), trashSession, true),
          ]
        : []),
    ]);
  }

  // -- tracks -------------------------------------------------------------

  /** A track holding notes, images or encounters, its kind kept so it
   *  doesn't follow what's put in it (images design §3.2), after `after` or
   *  at the end. */
  function createTrack(name: string, kind: TrackKind, after: string | null) {
    run(async () => {
      const made = await commandApi.createTrack(campaign!, name);
      await commandApi.kindTrack(campaign!, made, kind);
      if (after && index) {
        const order = index.tracks.filter((t) => t !== made);
        order.splice(order.indexOf(after) + 1, 0, made);
        await commandApi.orderTracks(campaign!, order);
      }
      await refreshIndex();
    });
  }

  function renameTrack(track: string, name: string): Promise<string | null> {
    return attempt(async () => {
      const open = bufState.path;
      const inside = open !== null && open.startsWith(`${track}/`);
      if (inside) await buffer.flush();
      const renamed = await commandApi.renameTrack(campaign!, track, name);
      if (inside) await buffer.retarget(renamed.name + open!.slice(track.length));
      if (openImage?.startsWith(`${track}/`)) openImage = renamed.name + openImage.slice(track.length);
      await refreshIndex();
    });
  }

  /** The tracks, dragged into a new order. The grid takes it at once, then
   *  the campaign keeps it (.unseen/command.json). */
  function orderTracks(order: string[]) {
    if (!index) return;
    index = { ...index, tracks: order };
    run(async () => {
      await commandApi.orderTracks(campaign!, order);
      await refreshIndex();
    });
  }

  /** A track's pigment, or none. The plate takes it at once, then the
   *  campaign keeps it (.unseen/command.json). */
  function pigmentTrack(track: string, pigment: string | null) {
    if (!index) return;
    const { [track]: _, ...others } = index.pigments;
    index = { ...index, pigments: pigment ? { ...others, [track]: pigment } : others };
    run(async () => {
      await commandApi.pigmentTrack(campaign!, track, pigment);
      await refreshIndex();
    });
  }

  /** Images just copied in, picked or dropped: into the armed beat if
   *  there is one, as a note started then would be, the last selected. */
  async function imagesAdded(paths: string[]) {
    if (!paths.length) return;
    if (armedBeat) for (const path of paths) await commandApi.setMember(campaign!, armedBeat, path, true);
    await refreshIndex();
    selected = paths[paths.length - 1];
  }

  /** Images picked for an image track, copied into it. */
  function addImages(track: string) {
    run(async () => imagesAdded(await commandApi.pickImages(campaign!, track)));
  }

  /** Images dropped from Finder on an image track, or on the shelf (no
   *  track), copied in: the campaign keeps what it uses. */
  function dropImages(files: File[], track: string | null) {
    run(async () => {
      const paths: string[] = [];
      for (const file of files) paths.push(await commandApi.addImage(campaign!, file.name, await file.arrayBuffer(), track));
      await imagesAdded(paths);
    });
  }

  /** A folder's notes, dragged into a new order in their column. The
   *  column takes it at once, then the campaign keeps it
   *  (.unseen/command.json). */
  function orderNotes(folder: string, names: string[]) {
    if (!index) return;
    index = { ...index, note_order: { ...index.note_order, [folder]: names } };
    run(async () => {
      await commandApi.orderNotes(campaign!, folder, names);
      await refreshIndex();
    });
  }

  function trashTrack(column: Column) {
    run(async () => {
      const confirmed = await confirmPrompt.request({
        title: m.command_panel_move_to_trash(),
        rows: [
          { label: m.command_panel_kind_track(), value: column.track },
          { label: m.command_panel_kind_notes(), value: String(column.count), to: m.command_panel_to_trash() },
        ],
        message: m.command_panel_trash_track_message(),
        confirmLabel: m.command_panel_move_to_trash(),
        danger: true,
      });
      if (!confirmed) return;
      if (bufState.path?.startsWith(`${column.track}/`)) await buffer.close(true);
      if (openImage?.startsWith(`${column.track}/`)) openImage = null;
      await commandApi.trash(campaign!, column.track);
      await refreshIndex();
    });
  }

  // -- campaigns ----------------------------------------------------------

  function openCampaign(name: string) {
    run(() => setCampaign(name));
  }

  /** New campaign: a fresh Untitled, as on a first launch. Rust opens it
   *  in every window; the list has to know it before this panel follows. */
  function newCampaign() {
    run(async () => {
      await commandApi.openUntitled();
      campaigns = await commandApi.listCampaigns();
    });
  }

  function renameCampaign(name: string): Promise<string | null> {
    return attempt(async () => {
      const old = campaign!;
      if (!(await mayLeaveNote())) return;
      await leaveCampaign();
      try {
        const renamed = await commandApi.renameCampaign(old, name);
        campaigns = await commandApi.listCampaigns();
        await setCampaign(renamed.name);
        await enterCampaign(renamed.name);
      } catch (e) {
        // Refused (the name is taken, say): back to the campaign as it was.
        await enterCampaign(old);
        throw e;
      }
    });
  }

  function trashCampaign() {
    run(async () => {
      const name = campaign!;
      const confirmed = await confirmPrompt.request({
        title: m.command_panel_move_to_trash(),
        rows: [
          { label: m.command_panel_kind_campaign(), value: name },
          { label: m.command_panel_kind_notes(), value: String(index?.notes.length ?? 0), to: m.command_panel_to_trash() },
        ],
        message: m.command_panel_trash_campaign_message(),
        confirmLabel: m.command_panel_move_to_trash(),
        danger: true,
      });
      if (!confirmed) return;
      await leaveCampaign();
      await commandApi.trash(name, null);
      // Command is never left on nothing: a fresh Untitled, as on a first launch.
      await commandApi.openUntitled();
      await loadRoot();
    });
  }

  /** The switcher, as Obsidian's for vaults: every campaign, the open one
   *  lit. Then, as the session's menu, New campaign and what acts on the
   *  open one, Move to Trash under a rule. */
  function campaignMenu(e: MouseEvent) {
    dropMenu(e, 'campaign', [
      ...campaigns.map((c) => choice(c, c === campaign, () => openCampaign(c))),
      ...(campaigns.length ? [divider] : []),
      action(m.command_panel_new_campaign(), newCampaign),
      ...(campaign
        ? [
            action(untitled ? m.command_panel_name_campaign() : m.command_panel_rename_campaign(), startRenaming),
            action(m.command_panel_show_in_finder(), () => reveal()),
            divider,
            action(m.command_panel_move_to_trash(), trashCampaign, true),
          ]
        : []),
    ]);
  }

  /** Open a switcher's menu. It hangs off the key's body, not the face
   *  clicked inside it, so it lines up with the key's outer edge. */
  function dropMenu(e: MouseEvent, key: 'campaign' | 'session', items: MenuItem[]) {
    const box = (e.currentTarget as HTMLElement).parentElement!.getBoundingClientRect();
    menu = switcher = { x: box.left, y: box.bottom + 4, items };
    switcherFor = key;
  }

  /** Right-click: what acts on the open campaign, as right-click manages a
   *  track or a note. */
  function manageMenu(e: MouseEvent) {
    if (!campaign) return;
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        action(m.command_panel_rename(), startRenaming),
        action(m.command_panel_show_in_finder(), () => reveal()),
        divider,
        action(m.command_panel_move_to_trash(), trashCampaign, true),
      ],
    };
  }

  // -- the inspector ------------------------------------------------------

  const STATUS_TEXT: Partial<Record<BufferState['status'], () => string>> = {
    dirty: m.command_panel_status_edited,
    saving: m.command_panel_status_saving,
  };
</script>


{#snippet dropCaret()}
  <!-- Font Awesome caret-right, turned down by .drop-caret -->
  <svg class="drop-caret" viewBox="96 64 512 512" fill="currentColor" aria-hidden="true">
    <path d={CARET_RIGHT} />
  </svg>
{/snippet}

<!-- Off the focus path, the selection stays but its ring steps down
     (--ring-dormant), as Legend Lore's carets do. -->
<section class="command" bind:this={root} class:dormant={$focusPath.tool !== 'command'}>
  <!-- Set aside, not unmounted, while the board fills the space: the keys
       come back as they were. -->
  <header class="bar" class:away={expanded}>
    {#if index}
      <!-- Leftmost, where Legend Lore's panel keys sit. The shelf is Prep's,
           so in Play the key stays put, dimmed and inert, and the switchers
           beside it don't move when Tab flips the view. -->
      <div class="panel-keys" class:dimmed={mode === 'play'} inert={mode === 'play'}>
        <LatchKey
          open={shelfOpen}
          lamp={false}
          title={(shelfOpen ? m.command_panel_shelf_hide() : m.command_panel_shelf_show()) + chordHint('sidebar.toggle')}
          label={m.command_panel_shelf_toggle()}
          onClick={() => (shelfOpen = !shelfOpen)}
        >
          <!-- Font Awesome "book-bookmark" icon (src/lib/ui/icons/book-bookmark-solid-full.svg):
               the campaign's loose notes. The box is spent's (SpendKey). -->
          <svg viewBox="0 0 640 640" fill="currentColor">
            <path d="M192 576L512 576C529.7 576 544 561.7 544 544C544 526.3 529.7 512 512 512L512 445.3C530.6 438.7 544 420.9 544 400L544 112C544 85.5 522.5 64 496 64L448 64L448 233.4C448 245.9 437.9 256 425.4 256C419.4 256 413.6 253.6 409.4 249.4L368 208L326.6 249.4C322.4 253.6 316.6 256 310.6 256C298.1 256 288 245.9 288 233.4L288 64L192 64C139 64 96 107 96 160L96 480C96 533 139 576 192 576zM160 480C160 462.3 174.3 448 192 448L448 448L448 512L192 512C174.3 512 160 497.7 160 480z" />
          </svg>
        </LatchKey>
      </div>
    {/if}
    <!-- The campaign and the session, each a key in its own well that opens
         its switcher; what acts on the open one is in that menu (and, for
         the campaign, on right-click too). -->
    <div class="key-body">
      <!-- Renamed in the key's place, face and width: the session's key
           stays put. Not gated on the campaign: a rename leaves it while
           the folder moves, and the field stays to show a refusal. -->
      {#if renaming}
        <span class="key-field" style:width={renameWidth ? `${renameWidth}px` : null}>
          <RenameField
            value={untitled || !campaign ? '' : campaign}
            placeholder={m.command_panel_campaign_name()}
            label={untitled ? m.command_panel_name_campaign() : m.command_panel_rename_campaign()}
            onCommit={async (name) => {
              const refusal = await renameCampaign(name);
              if (!refusal) renaming = false;
              return refusal;
            }}
            onCancel={() => (renaming = false)}
          />
        </span>
      {:else}
        <button
          bind:this={campaignFace}
          type="button"
          class="key-face campaign-key"
          class:untitled
          class:none={!campaign}
          class:open={sunk === 'campaign'}
          title={m.command_panel_campaigns()}
          on:click={campaignMenu}
          on:contextmenu|preventDefault={manageMenu}
        >
          <span class="key-name">{campaign ?? m.command_panel_no_campaign()}</span>
          {@render dropCaret()}
        </button>
      {/if}
    </div>
    {#if campaign}
      <!-- The session is the campaign's: Legend Lore's path mark between
           them, printed on the bar as a faceplate prints its signal flow,
           not a key. -->
      <span class="bar-sep" aria-hidden="true">›</span>
      <div class="key-body">
        {#if session}
          {@const current = session}
          <button
            type="button"
            class="key-face session-key"
            class:open={sunk === 'session'}
            title={m.command_panel_sessions()}
            on:click={sessionMenu}
          >
            <span class="key-name">{current.name}</span>
            {@render dropCaret()}
          </button>
          <!-- The well's second key starts the next session from the bar;
               the menu keeps New session too. -->
          <button type="button" class="key-face key-add" title={m.command_panel_new_session()} aria-label={m.command_panel_new_session()} on:click={newSession}>
            <!-- Font Awesome "plus" icon (src/lib/ui/icons/plus-solid-full.svg) -->
            <svg viewBox="0 0 640 640" fill="currentColor" aria-hidden="true">
              <path d="M352 128C352 110.3 337.7 96 320 96C302.3 96 288 110.3 288 128L288 288L128 288C110.3 288 96 302.3 96 320C96 337.7 110.3 352 128 352L288 352L288 512C288 529.7 302.3 544 320 544C337.7 544 352 529.7 352 512L352 352L512 352C529.7 352 544 337.7 544 320C544 302.3 529.7 288 512 288L352 288L352 128z" />
            </svg>
          </button>
        {:else}
          <button type="button" class="key-face session-key ghost" on:click={newSession}>{m.command_panel_add_session()}</button>
        {/if}
      </div>
    {/if}
    <span class="spacer"></span>
    {#if index}
      <!-- View switch — Legend Lore's (Header .view-switch): a picker, not a
           mode, so the current segment sits on a raised fill instead of
           lighting purple. Both glyphs are drawn with viewBox="64 64 512 512",
           the 640 box cropped, so they fill the segment as Legend Lore's
           folder-tree and layer-group do. -->
      <div class="view-switch" role="group" aria-label={m.command_panel_view_switch({ tool: 'Command' })}>
        <button
          class="view-segment"
          class:current={mode === 'prep'}
          on:click={() => void setMode('prep')}
          title={m.command_panel_prep() + chordHint('view.toggle')}
          aria-label={m.command_panel_prep()}
          aria-pressed={mode === 'prep'}
        >
          <!-- Font Awesome "table-columns" icon (src/lib/ui/icons/table-columns-solid-full.svg) -->
          <svg viewBox="64 64 512 512" fill="currentColor" class="toggle-icon">
            <path d="M96 160C96 124.7 124.7 96 160 96L480 96C515.3 96 544 124.7 544 160L544 480C544 515.3 515.3 544 480 544L160 544C124.7 544 96 515.3 96 480L96 160zM160 224L160 480L288 480L288 224L160 224zM480 224L352 224L352 480L480 480L480 224z"/>
          </svg>
        </button>
        <button
          class="view-segment"
          class:current={mode === 'play'}
          on:click={() => void setMode('play')}
          title={m.command_panel_play() + chordHint('view.toggle')}
          aria-label={m.command_panel_play()}
          aria-pressed={mode === 'play'}
        >
          <svg viewBox="64 64 512 512" fill="currentColor" class="toggle-icon">
            <path d={PLAY} />
          </svg>
        </button>
      </div>
      <!-- The beat column's key, on the side the column opens: between the
           view switch and the window's key. Prep's, so dimmed and inert in
           Play, as the shelf's. Its lamp answers for the beats as Legend
           Lore's collections lamp answers for the mix: lit while a beat is
           armed or live, so a hidden column still says so. -->
      <div class="panel-keys" class:dimmed={mode === 'play'} inert={mode === 'play'}>
        <LatchKey
          open={beatsOpen}
          lit={armed || !!live?.beat}
          title={beatsOpen ? m.command_panel_planner_hide() : m.command_panel_planner_show()}
          label={m.command_panel_planner_toggle()}
          onClick={toggleBeats}
        >
          <!-- Font Awesome "list-ol" icon (src/lib/ui/icons/list-ol-solid-full.svg) -->
          <svg viewBox="0 0 640 640" fill="currentColor">
            <path d="M64 136C64 122.8 74.7 112 88 112L136 112C149.3 112 160 122.7 160 136L160 240L184 240C197.3 240 208 250.7 208 264C208 277.3 197.3 288 184 288L88 288C74.7 288 64 277.3 64 264C64 250.7 74.7 240 88 240L112 240L112 160L88 160C74.7 160 64 149.3 64 136zM94.4 365.2C105.8 356.6 119.7 352 134 352L138.9 352C172.6 352 200 379.4 200 413.1C200 432.7 190.6 451 174.8 462.5L150.8 480L184 480C197.3 480 208 490.7 208 504C208 517.3 197.3 528 184 528L93.3 528C77.1 528 64 514.9 64 498.7C64 489.3 68.5 480.5 76.1 475L146.6 423.7C150 421.2 152 417.3 152 413.1C152 405.9 146.1 400 138.9 400L134 400C130.1 400 126.3 401.3 123.2 403.6L102.4 419.2C91.8 427.2 76.8 425 68.8 414.4C60.8 403.8 63 388.8 73.6 380.8L94.4 365.2zM288 128L544 128C561.7 128 576 142.3 576 160C576 177.7 561.7 192 544 192L288 192C270.3 192 256 177.7 256 160C256 142.3 270.3 128 288 128zM288 288L544 288C561.7 288 576 302.3 576 320C576 337.7 561.7 352 544 352L288 352C270.3 352 256 337.7 256 320C256 302.3 270.3 288 288 288zM288 448L544 448C561.7 448 576 462.3 576 480C576 497.7 561.7 512 544 512L288 512C270.3 512 256 497.7 256 480C256 462.3 270.3 448 288 448z"/>
          </svg>
        </LatchKey>
      </div>
    {/if}
    {@render windowKey?.()}
  </header>

  <div class="body">
    {#if !index}
      <div class="empty"></div>
    {:else}
      <div class="workspace" class:arming={mode === 'prep' && !!armedBeat} role="presentation" on:mousedown={releaseSelection}>
        {#if mode === 'play'}
          {#if session && campaign}
            <PlayView
              bind:this={play}
              {active}
              {campaign}
              {index}
              {session}
              {live}
              {images}
              {run}
              bind:playerOpen
              bind:trayOpen
              {boardViews}
              {boards}
              bodies={noteBodies}
              {expanded}
              onExpand={onFill}
              onLive={applyLive}
              onEdit={openPath}
              onFollow={followLink}
              onSpent={setSpent}
              onJot={jot}
            />
          {:else}
            <div class="empty">
              <p class="lede">{m.command_panel_play_empty()}</p>
              <ActionButton label={m.command_panel_new_session_action()} onClick={newSession} />
            </div>
          {/if}
        {:else}
        {#if shelfOpen && campaign}
          <ShelfSidebar
            bind:this={shelf}
            {campaign}
            {campaigns}
            places={settings?.places ?? []}
            {index}
            openPath={shown}
            selectedPath={selected}
            onSelect={(note) => select('shelf', note.path)}
            onSelectNew={(key) => select('shelf', key)}
            {members}
            {inSession}
            {armed}
            ambiguous={(path) => isAmbiguous(index!, path)}
            onOpen={(note) => openPath(note.path)}
            onToggleMember={toggleMember}
            onCreate={(name) => createNote('Shelf', name)}
            onRename={renameNote}
            onSpent={setSpent}
            onMove={moveNote}
            onDropImages={(files) => dropImages(files, null)}
            onReveal={(note) => reveal(note.path)}
            onTrash={(note) => trashNote(note)}
            onCopy={copyNote}
            onOpenEncounter={openEncounter}
            onAddPlace={addPlace}
            onForgetPlace={forgetPlace}
          />
        {/if}
        <div class="grid-pane">
          <TrackGrid
            bind:this={grid}
            {cols}
            pigments={index.pigments}
            kinds={index.kinds}
            openPath={shown}
            selectedPath={selected}
            onSelect={(note) => select('grid', note.path)}
            onSelectNew={(key) => select('grid', key)}
            {members}
            litBeatName={beatAt(focusedBeat)?.name ?? null}
            {inSession}
            {armed}
            ambiguous={(path) => isAmbiguous(index!, path)}
            onOpen={(note) => openPath(note.path)}
            onToggleMember={toggleMember}
            onSpent={setSpent}
            onCreateNote={createNote}
            onRenameNote={renameNote}
            onMoveNote={moveNote}
            onTrashNote={(note) => trashNote(note)}
            onRevealNote={(note) => reveal(note.path)}
            onCreateTrack={createTrack}
            onRenameTrack={renameTrack}
            onTrashTrack={trashTrack}
            onReorderTracks={orderTracks}
            onPigmentTrack={pigmentTrack}
            onAddImages={addImages}
            onDropImages={dropImages}
            onReorderNotes={orderNotes}
            onRevealTrack={(track) => reveal(track)}
            onOpenEncounter={openEncounter}
          />
        </div>

        {#if beatsOpen}
          <BeatColumn
            bind:this={beats}
            {rows}
            {spare}
            sessionName={session?.name ?? null}
            focusedPath={focusedBeat}
            armedPath={armedBeat}
            selectedPath={selected}
            onSelectNew={(key) => select('beats', key)}
            onSelect={selectBeat}
            onFocus={focusOn}
            onOpen={(beat) => openPath(beat.path)}
            onArm={armBeat}
            liveBeat={live?.beat ?? null}
            onStop={stopLive}
            onCreate={createBeat}
            onWrite={writeBeat}
            onAddToPlan={(beat, to) => editPlan('add', { beat: beat.path, to })}
            onMove={(row, to) => editPlan('move', { at: row.at, to, expect: row.link })}
            onRemove={(row) => editPlan('remove', { at: row.at, expect: row.link })}
            onRename={renameNote}
            onSpent={setSpent}
            onReveal={(beat) => reveal(beat.path)}
            onTrash={(beat) => trashNote(beat, m.command_panel_kind_beat())}
            onDropNote={addToBeat}
            onReorder={orderBeats}
          />
        {/if}
        {/if}

        <!-- Kept mounted while closed, so a note opening has an editor to
             land in; closed, it gives the grid its width back. -->
        <aside class="inspector" class:closed={!inspecting}>
          {#if inspecting}
            <!-- Legend Lore's inspector plate (InspectorPlate), level with the
                 track and beat plates across the seam: where the note lives
                 (its track, the pigment standing where the system's shield
                 does), the group › name path, and the plate's bracketed
                 actions, so the text below gets the pane's height. Spent
                 is a readout here; the rows' menus mark it. -->
            <div class="inspector-plate nameplate">
              <div class="line">
                {#if openEntry?.track}
                  {@const pigment = index?.pigments[openEntry.track]}
                  <span class="source">
                    {#if pigment}<span class="swatch" style:background={pigment} aria-hidden="true"></span>{/if}
                    <span class="source-track">{openEntry.track}</span>
                  </span>
                  <span class="rule" aria-hidden="true"></span>
                {/if}
                <span class="path">
                  {#if openEntry?.group}
                    <span class="path-head">
                      <span class="segment">{openEntry.group}</span>
                      <span class="sep" aria-hidden="true">›</span>
                    </span>
                  {/if}
                  <!-- The title is the note's name field, as Obsidian's inline
                       title: any note renames here, a beat or a session
                       included. Not while the disk and the editor disagree. -->
                  {#if renamingOpen && shown}
                    {@const path = shown}
                    <span class="note-name-field">
                      <RenameField
                        value={openEntry ? nameParts(openEntry).stem : openName}
                        placeholder={m.command_panel_note_name()}
                        label={m.command_panel_rename_note()}
                        onCommit={async (name) => {
                          const refusal = await renameNote({ name: openName, path }, name);
                          if (!refusal) renamingOpen = false;
                          return refusal;
                        }}
                        onCancel={() => (renamingOpen = false)}
                      />
                    </span>
                  {:else}
                    <button
                      type="button"
                      class="note-name"
                      title={m.command_panel_rename()}
                      disabled={!renamable}
                      on:click={() => (renamingOpen = true)}
                    >{openName}</button>
                  {/if}
                </span>
              </div>
              {#if openEntry?.spent}
                <span class="readout">{m.command_panel_spent({ spent: openEntry.spent })}</span>
              {/if}
              {#if STATUS_TEXT[bufState.status]}
                <span class="readout">{STATUS_TEXT[bufState.status]?.()}</span>
              {/if}
              <!-- Names what it switches to, as the plate's other actions
                   name what they do. An image is only shown. -->
              {#if !openImage}
                <button
                  type="button"
                  class="plate-btn"
                  title={(reading ? m.command_panel_edit_title() : m.command_panel_read_title()) + chordHint('command.read')}
                  on:click={toggleReading}
                >{reading ? m.command_panel_edit() : m.command_panel_read()}</button>
              {/if}
              {#if openEntry?.source}
                {@const source = openEntry.source}
                <button
                  type="button"
                  class="plate-btn"
                  title={m.command_panel_source_title()}
                  on:click={() => void openUrl(source).catch((e) => (error = String(e)))}
                >{m.command_panel_source()}</button>
              {/if}
              <button type="button" class="plate-btn" title={openImage ? m.command_panel_close_image() : m.command_panel_close_note()} on:click={() => run(closeInspector)}>{m.command_panel_close()}</button>
            </div>
            {#if bufState.status === 'conflict'}
              <div class="notice" role="alert">
                <span>{m.command_panel_conflict()}</span>
                <ActionButton label={m.command_panel_reload()} title={m.command_panel_reload_title()} onClick={() => void buffer.reload()} />
                <ActionButton label={m.command_panel_keep_mine()} title={m.command_panel_keep_mine_title()} onClick={() => void buffer.keepMine()} />
              </div>
            {:else if bufState.status === 'unreadable'}
              <div class="notice" role="alert">
                <span>{m.command_panel_unreadable()}</span>
              </div>
            {:else if bufState.error}
              <div class="notice" role="alert"><span>{m.command_panel_not_saved({ error: bufState.error })}</span></div>
            {/if}
          {/if}
          {#if openImage}
            <!-- An image is shown, fitted to the pane's width on the vellum
                 (images design §4). -->
            <div class="editor-slot image-view">
              {#if imageFailed}
                <div class="notice" role="alert"><span>{m.command_panel_image_failed()}</span></div>
              {:else}
                <img src={images.file(openImage)} alt={openName} on:error={() => (imageFailed = true)} />
              {/if}
            </div>
          {/if}
          <!-- Reading hides the editor rather than unmounting it, so its
               undo history and caret are there on the way back. -->
          {#if reading && bufState.status !== 'empty'}
            <div class="editor-slot">
              <NoteReader
                text={noteText}
                path={bufState.path}
                resolves={(target) => !!index && !!linkedNote(index, target)}
                {images}
                onFollow={followLink}
                onError={(message) => (error = message)}
              />
            </div>
          {/if}
          <div class="editor-slot" class:hidden={reading || openImage !== null}>
            <NoteEditor
              bind:this={editor}
              names={() => (index ? linkableNames(index) : [])}
              resolves={(target) => !!index && !!linkedNote(index, target)}
              onEdit={(content) => {
                noteText = content;
                buffer.edit(content);
              }}
              onFollow={followLink}
              readOnly={bufState.status === 'empty' || bufState.status === 'unreadable'}
            />
          </div>
        </aside>
      </div>
    {/if}
  </div>

  {#if error}
    <div class="error-line" role="alert">
      <span class="error-text">{error}</span>
      <ActionButton label={m.command_panel_dismiss()} onClick={() => (error = null)} />
    </div>
  {/if}
</section>

{#if statusSlot}
  <div class="status-section" use:hoist={statusSlot}>
    <SessionStatus {campaign} session={session?.name ?? null} liveBeat={beatAt(live?.beat ?? null)?.name ?? null} />
  </div>
{/if}

{#if menu}
  <CommandMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => (menu = null)} />
{/if}

<style>
  .command.dormant {
    --ring-focus: var(--ring-dormant);
  }
  .command {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--bg-app);
    color: var(--text-primary);
  }

  .bar {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    height: var(--header-height);
    /* Legend Lore's header inset (Header .header), so the wells at either
       end sit where its keys do. Its header has no bottom rule; the 1px on
       top gives back what this one's takes, so the keys centre at the same
       height and don't jump between tabs. */
    padding: 1px 0.5rem 0;
    background: var(--bg-header);
    border-bottom: 1px solid var(--border-subtle);
  }

  .bar.away {
    display: none;
  }

  /* The campaign and session keys, each in a latch's well (LatchKey
     .key-well), so they share one outline and floor with every well here.
     A name is its switcher's pick, so it sits on the raised fill as the
     current view segment and tab do, and sinks to the floor while its menu
     is open. Hover lightens the ink only, as on a latch. The session's well
     holds a second key, New session. */
  .key-body {
    flex-shrink: 0;
    display: flex;
    gap: 2px;
    padding: 2px;
    background: var(--bg-app);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-well);
  }

  .key-face {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    max-width: 16rem;
    height: 22px;
    padding: 0 0.5rem 0 0.55rem;
    background: var(--bg-header);
    border: none;
    border-radius: var(--radius-md);
    /* Both keys in one voice, the body face. The name is what's in
       effect, so it's lit as the current tab and view segment are: primary
       ink, while what's off (+ session, no campaign) stays tertiary. */
    font-family: var(--font-body);
    font-size: 0.95rem;
    color: var(--text-primary);
    cursor: pointer;
    transition: all var(--transition-fast);
    /* A right-click would otherwise select the word under it. */
    -webkit-user-select: none;
    user-select: none;
  }

  .key-face:active {
    transform: scale(0.97);
  }

  .key-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: left;
  }

  /* New session, the session well's second key: a latch's width, 2px from
     the switcher as Prep is from Play. An action, so it sits on the floor
     in off-ink until the pointer's on it, as a latch's glyph does. */
  .key-add {
    justify-content: center;
    width: 26px;
    padding: 0;
    background: transparent;
    color: var(--text-tertiary);
  }

  .key-add svg {
    width: 12px;
    height: 12px;
  }

  /* Font Awesome caret-right turned down: always a drop, never a
     disclosure, so it doesn't take app.css's .caret. */
  .drop-caret {
    flex-shrink: 0;
    width: 8px;
    height: 8px;
    transform: rotate(90deg);
    color: var(--text-tertiary);
    transition: color var(--transition-fast);
  }

  .key-face:hover .drop-caret,
  .key-face.open .drop-caret {
    color: var(--text-primary);
  }

  .campaign-key {
    min-width: 9rem;
  }

  /* Not named yet. Italic says so without a badge; Name campaign, in its
     menu, is the way out. */
  .campaign-key.untitled,
  .campaign-key.none {
    font-style: italic;
  }

  /* Nothing picked: no campaign, or a campaign with no session yet. Off,
     so on the floor in tertiary ink. */
  .campaign-key.none,
  .session-key.ghost {
    background: transparent;
    color: var(--text-tertiary);
  }

  /* Late, so hover brightens every key's ink, the dim ones included. */
  .key-face:hover {
    color: var(--text-primary);
  }

  .key-face.open {
    background: transparent;
    color: var(--text-primary);
  }

  /* The campaign key's face while it's renamed: its height, inset and
     face, upright even for an Untitled one, so the name is typed where it
     was read. */
  .key-field {
    display: flex;
    align-items: center;
    height: 22px;
    min-width: 9rem;
    padding: 0 0.5rem 0 0.55rem;
    font-family: var(--font-body);
    font-size: 0.95rem;
  }

  /* Legend Lore's path mark (InspectorPlate .sep), printed on the panel
     rather than lit: secondary ink, a step above its tertiary so it sits
     with the names; the bar's gap spaces it. */
  .bar-sep {
    flex-shrink: 0;
    color: var(--text-secondary);
    -webkit-user-select: none;
    user-select: none;
  }

  .spacer {
    flex: 1;
  }

  .body {
    flex: 1;
    min-height: 0;
  }

  .empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1rem;
    padding: 2rem;
  }

  .lede {
    margin: 0;
    max-width: 28rem;
    text-align: center;
    color: var(--text-secondary);
  }

  .workspace {
    height: 100%;
    display: flex;
  }

  .workspace > .empty {
    flex: 1;
  }

  .grid-pane {
    flex: 1;
    min-width: 0;
  }

  /* While a beat is armed, a click on a note edits the beat: the cursor
     says so before the click does. */
  .workspace.arming .grid-pane {
    cursor: copy;
  }

  /* Legend Lore's panel keys (Header .panel-keys): latches side by side. */
  .panel-keys {
    display: flex;
    gap: 0.3rem;
  }

  .panel-keys.dimmed {
    opacity: var(--opacity-out-of-scope);
  }

  /* Prep ⇄ Play: Legend Lore's view switch (Header .view-switch), rule for
     rule — two icon segments in a darker well, the current one raised. */
  .view-switch {
    display: flex;
    gap: 2px;
    padding: 2px;
    background: var(--bg-app);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-well);
    flex-shrink: 0;
  }

  .view-segment {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 22px;
    background: transparent;
    border: none;
    border-radius: var(--radius-md);
    color: var(--text-tertiary);
    cursor: pointer;
    padding: 0;
    transition: all var(--transition-fast);
  }

  .view-segment:hover {
    color: var(--text-primary);
  }

  .view-segment.current {
    background: var(--bg-header);
    color: var(--text-primary);
  }

  .toggle-icon {
    width: 14px;
    height: 14px;
    display: block;
  }

  /* The inspector reads on vellum, as Legend Lore's does. */
  .inspector {
    flex: 0 0 min(36%, 30rem);
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-vellum);
    border-left: 1px solid var(--border-subtle);
  }

  .inspector.closed {
    display: none;
  }

  /* InspectorPlate's, at the track plates' height and inset (TrackGrid
     .nameplate) and ruled below as they are. Padded on the left to the
     text's inset (editorTheme .cm-content), so the path starts over the
     note it names. */
  .inspector-plate {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 0.2rem 0.9rem 0.15rem 1.1rem;
    border-bottom: 1px solid var(--border-subtle);
    font-family: var(--font-body);
  }

  /* One baseline for the track and the path, as InspectorPlate .line:
     centring each in its own box lets Crimson and Almendra drift apart. */
  .line {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
  }

  /* The track, in the row voice InspectorPlate gives the book and system. */
  .source {
    flex: 0 0 auto;
    max-width: 10rem;
    display: flex;
    align-items: baseline;
    gap: 0.35rem;
    overflow: hidden;
    white-space: nowrap;
    font-size: 0.75rem;
    color: var(--text-secondary);
  }

  .source-track {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* The track's pigment, square as its plate (no glow: it names the
     track, it isn't lit), where the system's shield stands in Legend Lore. */
  .swatch {
    flex-shrink: 0;
    align-self: center;
    width: 7px;
    height: 7px;
    border-radius: var(--radius-cell);
  }

  /* The scope bar's master rule, between the track and the path. */
  .rule {
    flex-shrink: 0;
    align-self: center;
    width: 1px;
    height: 12px;
    background: var(--bg-category);
  }

  /* One line, and the name keeps its full width: only the group gives way
     (InspectorPlate .path; no shrink ratios, WebKit doesn't honour them). */
  .path {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    overflow: hidden;
    white-space: nowrap;
  }

  .path-head {
    flex: 0 1 auto;
    min-width: 0;
    display: flex;
    align-items: baseline;
    overflow: hidden;
    font-size: 0.75rem;
    font-variant-caps: all-small-caps;
    letter-spacing: 0.04em;
    color: var(--text-secondary);
  }

  .segment {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sep {
    flex-shrink: 0;
    margin: 0 0.3rem;
    color: var(--text-tertiary);
    -webkit-user-select: none;
    user-select: none;
  }

  /* The leaf, InspectorPlate's .title. The pad and its negative margin let
     the hover fill reach past the letters while the name stays put. */
  .note-name {
    flex: 0 0 auto;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-left: -0.2rem;
    padding: 0 0.2rem;
    background: none;
    border: none;
    border-radius: var(--radius-sm);
    font-family: var(--font-heading);
    font-size: 0.8rem;
    color: var(--text-primary);
    text-align: left;
    cursor: text;
    transition: background var(--transition-fast);
  }

  .note-name:hover:not(:disabled) {
    background: var(--bg-focused);
  }

  .note-name:disabled {
    cursor: default;
  }

  /* As a Legend Lore rename: the field starts where the name did, in the
     title's face and size. */
  .note-name-field {
    flex: 1;
    min-width: 0;
    max-width: 22rem;
    font-family: var(--font-heading);
    font-size: 0.8rem;
  }

  .readout {
    flex-shrink: 0;
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
    color: var(--text-tertiary);
  }

  .inspector-plate .plate-btn {
    flex-shrink: 0;
    white-space: nowrap;
  }

  .notice {
    flex-shrink: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0.6rem;
    padding: 0.4rem 1.1rem;
    font-size: 0.85rem;
    color: var(--text-danger);
    border-bottom: 1px solid var(--border-subtle);
  }

  .editor-slot {
    flex: 1;
    min-height: 0;
  }

  .editor-slot.hidden {
    display: none;
  }

  .image-view {
    overflow-y: auto;
    padding: 0.75rem 1rem;
  }

  .image-view img {
    display: block;
    max-width: 100%;
    height: auto;
    margin: 0 auto;
  }

  .error-line {
    flex-shrink: 0;
    display: flex;
    align-items: baseline;
    gap: 0.75rem;
    padding: 0.3rem 0.75rem;
    font-size: 0.85rem;
    color: var(--text-danger);
    background: var(--bg-container);
    border-top: 1px solid var(--border-subtle);
  }

  .error-text {
    flex: 1;
    min-width: 0;
  }
</style>
