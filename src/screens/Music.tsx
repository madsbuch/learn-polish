import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { onSignal } from "../lib/events";

import { Cover } from "../components/Cover";
import {
  ArrowDownIcon,
  ArrowUpIcon,
  CheckIcon,
  CloseIcon,
  MoreIcon,
  PlayerIcon,
  PlusIcon,
  SortIcon,
  SpeakerIcon,
} from "../components/icons";
import { Lyrics } from "../components/Lyrics";
import { AddToPlaylist, useTrackExport } from "../components/TrackActions";
import {
  Badge,
  Banner,
  Button,
  Choice,
  ChoiceRow,
  ConfirmButton,
  EmptyState,
  IconButton,
  Inline,
  List,
  ListEmpty,
  ListItem,
  Screen,
  Section,
  Segmented,
  Spinner,
  SplitView,
  Stack,
  Text,
  useWideLayout,
} from "../design";
import { api, errorMessage } from "../lib/api";
import { toast } from "../lib/toast";
import {
  currentItem,
  formatTime,
  libraryQueue,
  playQueue,
  syncLibrary,
  toggle,
  usePlayer,
  type QueueSource,
  type TakeItem,
} from "../lib/player";
import type { Playlist, PlaylistId, Settings, Song, SongId, SourceId, TrackId, WikiSource } from "../lib/schemas";
import { EpisodeSources, PodcastSound } from "../components/Podcast";
import { SourceReader } from "../components/Sources";
import { go, goUp, open, useAddress, type Address, type Segment } from "../lib/navigation";
import { PodcastComposer } from "./PodcastComposer";
import { RadioCard } from "./Radio";
import { SongComposer } from "./SongComposer";
import { useSyncReload } from "../lib/sync";

/**
 * The music library: songs and playlists. Playing happens in the player
 * (the bar above the tabs, and the full screen it opens); this screen only
 * chooses what to play and manages the collection.
 */
/** What the Music tab shows beside (or instead of) its library: the address's to say. */
type View =
  | { kind: "library" }
  | { kind: "song"; songId: SongId }
  | { kind: "playlist"; playlistId: PlaylistId }
  | { kind: "compose"; what: "song" | "podcast" }
  | { kind: "article"; songId: SongId; sourceId: SourceId };

/** The Music tab's view at an address. */
function viewOf(address: Address): View {
  if (address.tab !== "music") return { kind: "library" };
  const [first, second] = address.trail;
  if (first?.kind === "song" && second?.kind === "source")
    return { kind: "article", songId: first.id, sourceId: second.id };
  if (first?.kind === "song") return { kind: "song", songId: first.id };
  if (first?.kind === "playlist") return { kind: "playlist", playlistId: first.id };
  if (first?.kind === "compose") return { kind: "compose", what: first.what };
  return { kind: "library" };
}

/** Shows a view of the Music tab: beside the library, another one replaces it. */
function showView(view: View): void {
  const trail: Segment[] =
    view.kind === "song"
      ? [{ kind: "song", id: view.songId }]
      : view.kind === "playlist"
        ? [{ kind: "playlist", id: view.playlistId }]
        : view.kind === "compose"
          ? [{ kind: "compose", what: view.what }]
          : view.kind === "article"
            ? [{ kind: "song", id: view.songId }, { kind: "source", id: view.sourceId }]
            : [];
  go({ tab: "music", trail });
}

/** Every downloaded take, in library order. */
function allTakes(songs: Song[]): TakeItem[] {
  return songs
    .filter((song) => song.status === "ready")
    .flatMap((song) => song.tracks.map((track) => ({ song, track })));
}

/** What a song or episode still being made is doing. */
function making(song: Song): string {
  if (song.kind !== "podcast") return "Suno is singing… (2–4 min)";
  if (song.sections.length > 0) return "Recording…";
  return song.origin?.news ? "Reading today's news…" : "Writing the script…";
}

/** A row's subtitle: a song's chorus, or that it is a podcast. */
// Spec: RADIO-3
function describe(song: Song): string {
  // News episodes share a title: the day tells them apart.
  const day = new Date(song.createdAt * 1000).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
  const what = song.origin?.news
    ? `News · ${day}`
    : song.kind === "podcast"
      ? `Podcast · ${song.chorusPl}`
      : `„${song.chorusPl}”`;
  return song.origin?.madeBy === "radio" ? `Radio · ${what}` : what;
}

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}

/**
 * What is playing, at the top of the Music tab, while something is: the way
 * into the full player. Controls outside the app live in the phone's media
 * controls (control center, lock screen).
 */
function NowPlaying({ onOpen }: { onOpen: () => void }) {
  const player = usePlayer();
  const item = currentItem(player);
  // The radio shows what it plays on its own card.
  if (!item || player.owner === "radio") return null;
  return (
    <div className="now-playing">
      <List>
        <ListItem
          leading={<Cover fileId={item.track?.imageFileId ?? null} size={44} />}
          title={item.song?.title ?? "Radio"}
          subtitle={player.cast ? `Now playing on ${player.cast.device.name}` : "Now playing"}
          label="Open the player"
          onClick={onOpen}
          trailing={
            <IconButton
              icon={
                <span className="icon-swap" key={player.playing ? "pause" : "play"}>
                  {player.playing ? <PlayerIcon.pause size={20} /> : <PlayerIcon.play size={20} />}
                </span>
              }
              label={player.playing ? "Pause" : "Play"}
              onClick={toggle}
            />
          }
        />
      </List>
    </div>
  );
}

/** The library as last loaded, kept while the app runs (see Music). */
let cachedSongs: Song[] | null = null;
let cachedPlaylists: Playlist[] | null = null;

/**
 * Loads the library in the background, a moment after the app starts, so
 * even the first visit to Music finds it ready.
 */
export function preloadLibrary(): void {
  if (cachedSongs !== null) return;
  void api
    .songsList()
    .then((list) => {
      if (cachedSongs === null) cachedSongs = list;
    })
    .catch(() => {});
  void api
    .playlistsList()
    .then((list) => {
      if (cachedPlaylists === null) cachedPlaylists = list;
    })
    .catch(() => {});
}

export function Music({
  settings,
  onOpenSettings,
}: {
  settings: Settings;
  onOpenSettings: () => void;
}) {
  const library = useLibrary();
  const { songs, playlists, setPlaylists, refresh, fresh } = library;
  const [tab, setTab] = useState<"songs" | "playlists">("songs");
  const view = viewOf(useAddress());
  const [selecting, setSelecting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // A playlist open: its list shows beside it.
  const shownTab = view.kind === "playlist" ? "playlists" : tab;

  const tracks = useMemo(() => {
    const map = new Map<TrackId, TakeItem>();
    for (const item of allTakes(songs ?? [])) map.set(item.track.id, item);
    return map;
  }, [songs]);

  const back = () => {
    setError(null);
    goUp();
  };

  // A song or playlist deleted elsewhere (another device): the page gives way.
  // Spec: SHELL-26
  const gone =
    fresh &&
    ((view.kind === "song" && !songs?.some((entry) => entry.id === view.songId)) ||
      (view.kind === "playlist" && !playlists?.some((entry) => entry.id === view.playlistId)));
  useEffect(() => {
    if (gone) goUp();
  }, [gone]);

  // On a wide window the library stays on the left and what is open in it
  // shows beside it, without a way back (the library is in view); the
  // address is the same at every width.
  // Spec: SHELL-24
  const wide = useWideLayout();
  const onBack = wide ? undefined : back;

  let detail: ReactNode = null;
  if (view.kind === "compose") {
    const created = () => {
      back();
      refresh();
    };
    detail =
      view.what === "podcast" ? (
        <PodcastComposer
          settings={settings}
          onCancel={back}
          onCreated={created}
          onSwitch={() => showView({ kind: "compose", what: "song" })}
        />
      ) : (
        <SongComposer
          settings={settings}
          onCancel={back}
          onCreated={created}
          onSwitch={() => showView({ kind: "compose", what: "podcast" })}
        />
      );
  }

  const feedback = <>{error ? <Banner tone="error">{error}</Banner> : null}</>;

  if (view.kind === "song") {
    detail = <SongDetail songId={view.songId} library={library} onBack={onBack} feedback={feedback} />;
  }

  if (view.kind === "article") {
    const songId = view.songId;
    detail = <SourceReader sourceId={view.sourceId} load={() => api.songSources(songId)} onBack={goUp} />;
  }

  if (view.kind === "playlist") {
    const playlist = playlists?.find((entry) => entry.id === view.playlistId);
    detail = (
      <Screen title={playlist?.name ?? "Playlist"} onBack={onBack}>
        {feedback}
        {playlist ? (
          <PlaylistPage
            playlist={playlist}
            tracks={tracks}
            onChanged={(next) =>
              setPlaylists((current) => (current ?? []).map((entry) => (entry.id === next.id ? next : entry)))
            }
            onDeleted={() => {
              back();
              refresh();
            }}
            onError={(text) => toast(text, "error")}
          />
        ) : playlists === null ? (
          <Spinner />
        ) : (
          <EmptyState title="This playlist no longer exists" />
        )}
      </Screen>
    );
  }

  // Songs need both keys; podcasts only OpenRouter's.
  const ready = settings.hasApiKey;
  if (detail !== null && !wide) return detail;

  const libraryScreen = (
    <Screen
      title="Music"
      info={
        <>
          <p>
            Short lines in English, then straight into Polish — and a Polish chorus that gets stuck in your head. Play
            them on repeat.
          </p>
          <p>
            Make one with <b>+</b>: pick a theme and a chorus sentence, the songwriter drafts the lyrics, and Suno sings
            two takes. Put the ones you like into playlists, and save or share any take as an MP3.
          </p>
          <p>
            Or make a <b>podcast</b>: a short spoken episode on a subject you like, written from a Wikipedia article.
            Every sentence is said in English, then in Polish.
          </p>
        </>
      }
      actions={
        <IconButton
          variant="primary"
          icon={<PlusIcon />}
          label="New song or podcast"
          disabled={!ready}
          onClick={() => showView({ kind: "compose", what: "song" })}
        />
      }
    >
      {feedback}

      <RadioCard onOpen={() => go({ tab: "music", trail: [{ kind: "radio" }] })} />

      <NowPlaying onOpen={() => go({ tab: "music", trail: [{ kind: "playing" }] })} />

      <TodaysNews
        songs={songs}
        canMake={ready}
        onOpen={(songId) => showView({ kind: "song", songId })}
        onMade={refresh}
      />

      {!ready || !settings.hasKieKey ? (
        <Banner tone="info">
          {!settings.hasKieKey && !settings.hasApiKey
            ? "Making songs needs kie.ai and OpenRouter keys; podcasts need the OpenRouter key. "
            : !settings.hasKieKey
              ? "Making songs needs a kie.ai key; podcasts work without one. "
              : "Making songs and podcasts needs an OpenRouter key. "}
          <Button variant="plain" onClick={onOpenSettings}>
            Open Settings
          </Button>
        </Banner>
      ) : null}

      <Segmented
        value={shownTab}
        onChange={(next) => {
          setTab(next);
          setSelecting(false);
          if (view.kind === "playlist" && next === "songs") showView({ kind: "library" });
        }}
        options={[
          { value: "songs", label: "Songs" },
          { value: "playlists", label: "Playlists" },
        ]}
      />

      {tab === "songs" ? (
        <SongList
          songs={songs}
          selecting={selecting}
          onSelecting={setSelecting}
          onOpen={(songId) => showView({ kind: "song", songId })}
          onCompose={ready ? () => showView({ kind: "compose", what: "song" }) : undefined}
          onDeleted={refresh}
          onError={(text) => toast(text, "error")}
        />
      ) : (
        <PlaylistList
          playlists={playlists}
          tracks={tracks}
          current={wide && view.kind === "playlist" ? view.playlistId : undefined}
          onOpen={(playlistId) => showView({ kind: "playlist", playlistId })}
          onCreated={(playlist) => {
            setPlaylists((current) => [playlist, ...(current ?? [])]);
            showView({ kind: "playlist", playlistId: playlist.id });
          }}
          onError={(text) => toast(text, "error")}
        />
      )}
    </Screen>
  );
  if (!wide) return libraryScreen;
  return (
    <SplitView
      list={libraryScreen}
      detail={
        detail ?? (
          <Screen>
            <EmptyState icon="🎵" title="Pick a song or a playlist">
              It opens here, beside your library{ready ? " — or make a new song or podcast with +" : ""}.
            </EmptyState>
          </Screen>
        )
      }
    />
  );
}

/** The library, loaded and kept fresh (sync, songs finishing in the background). */
function useLibrary() {
  // The last library seen shows at once; a fresh one replaces it when it
  // arrives, so opening the tab never waits.
  const [songs, setSongs] = useState<Song[] | null>(cachedSongs);
  const [playlists, setPlaylists] = useState<Playlist[] | null>(cachedPlaylists);
  /** Both lists are as loaded since this screen opened, not remembered from before. */
  const [fresh, setFresh] = useState(false);
  const refresh = useCallback(() => {
    void Promise.all([
      api.songsList().then((list) => {
        cachedSongs = list;
        setSongs(list);
        syncLibrary(list);
      }),
      api.playlistsList().then((list) => {
        cachedPlaylists = list;
        setPlaylists(list);
      }),
    ])
      .then(() => setFresh(true))
      .catch((cause) => toast(errorMessage(cause), "error"));
  }, []);

  useEffect(refresh, [refresh]);
  // Songs and playlists from another device (sync).
  useSyncReload(refresh);

  // Songs finish in the background; the backend says when.
  useEffect(() => {
    const unlisten = onSignal("songs://changed", refresh);
    return () => {
      void unlisten.then((off) => off());
    };
  }, [refresh]);
  return { songs, playlists, setPlaylists, refresh, fresh };
}

/** A song's page: in the Music tab, or opened from another page (an id chip, a tutor's action). */
function SongDetail({
  songId,
  library,
  onBack,
  feedback,
}: {
  songId: SongId;
  library: ReturnType<typeof useLibrary>;
  onBack?: () => void;
  feedback?: ReactNode;
}) {
  const { songs, refresh } = library;
  const song = songs?.find((entry) => entry.id === songId);
  return (
    <Screen title={song?.kind === "podcast" ? "Podcast" : "Song"} onBack={onBack}>
      {feedback}
      {song ? (
        <SongPage
          song={song}
          library={songs ?? []}
          onChanged={refresh}
          onDeleted={() => {
            goUp();
            refresh();
          }}
          // Confirmations and failed actions float over the screen, seen
          // wherever the page is scrolled.
          onMessage={(text, isError = false) => toast(text, isError ? "error" : "ok")}
          onPractise={async () => {
            try {
              open({ kind: "lesson", id: (await api.lessonForSong(song.id)).id });
            } catch (cause) {
              toast(errorMessage(cause), "error");
            }
          }}
          onRead={(source) => open({ kind: "source", id: source.id })}
        />
      ) : songs === null ? (
        <Spinner />
      ) : (
        <EmptyState title="This song no longer exists" />
      )}
    </Screen>
  );
}

/** A song opened from a page outside the Music tab, above that page. */
export function SongScreen({ songId }: { songId: SongId }) {
  const library = useLibrary();
  const { songs, fresh } = library;
  // Spec: SHELL-26
  const gone = fresh && !songs?.some((entry) => entry.id === songId);
  useEffect(() => {
    if (gone) goUp();
  }, [gone]);
  return <SongDetail songId={songId} library={library} onBack={goUp} />;
}

/** Play and Shuffle for a list of takes. */
function PlayButtons({ queue, source }: { queue: TakeItem[]; source: QueueSource }) {
  if (queue.length === 0) return null;
  return (
    <Inline gap={2}>
      <div className="grow">
        <Button variant="primary" wide icon={<PlayerIcon.play size={16} />} onClick={() => playQueue(queue, 0, { source })}>
          Play
        </Button>
      </div>
      <div className="grow">
        <Button
          wide
          icon={<PlayerIcon.shuffle />}
          onClick={() => playQueue(queue, Math.floor(Math.random() * queue.length), { shuffle: true, source })}
        >
          Shuffle
        </Button>
      </div>
    </Inline>
  );
}

/** A cover that shows play/pause over it while its take is the one playing. */
function TrackCover({ item, size = 48 }: { item: TakeItem; size?: number }) {
  const player = usePlayer();
  const current = currentItem(player)?.track?.id === item.track.id;
  return (
    <span className="cover-wrap">
      <Cover fileId={item.track.imageFileId} size={size} />
      {current ? (
        <span className="cover-badge">
          {player.playing ? <PlayerIcon.pause size={16} /> : <PlayerIcon.play size={16} />}
        </span>
      ) : null}
    </span>
  );
}

function useIsCurrent(trackId: TrackId): boolean {
  const player = usePlayer();
  return currentItem(player)?.track?.id === trackId;
}

/** A row that plays its take when tapped, or pauses it while it plays. */
function TrackRow({
  item,
  subtitle,
  onPlay,
  trailing,
}: {
  item: TakeItem;
  subtitle: string;
  onPlay: () => void;
  trailing?: ReactNode;
}) {
  const current = useIsCurrent(item.track.id);
  return (
    <ListItem
      leading={<TrackCover item={item} />}
      title={item.song.title}
      subtitle={subtitle}
      selected={current}
      label={`Play ${item.song.title}`}
      onClick={() => (current ? toggle() : onPlay())}
      trailing={trailing}
      chevron={false}
    />
  );
}

// ------------------------------------------------------------------ songs

/** What the library can be narrowed to (`library.filters`). */
// Spec: SONG-13
const FILTERS = [
  { value: "all", label: "All" },
  { value: "songs", label: "Songs" },
  { value: "podcasts", label: "Podcasts" },
  { value: "news", label: "News" },
] as const;
type Filter = (typeof FILTERS)[number]["value"];

/** How the library can be ordered (`library.orders`). */
// Spec: SONG-13
const ORDERS = [
  { value: "newest", label: "Newest" },
  { value: "played", label: "Most played" },
  { value: "unheard", label: "Not heard lately" },
] as const;
type Order = (typeof ORDERS)[number]["value"];

/** When today began on this device's clock, in seconds since 1970. */
function startOfToday(): number {
  const midnight = new Date();
  midnight.setHours(0, 0, 0, 0);
  return midnight.getTime() / 1000;
}

function isNews(song: Song): boolean {
  return song.kind === "podcast" && Boolean(song.origin?.news);
}

function fitsFilter(song: Song, filter: Filter): boolean {
  if (filter === "songs") return song.kind !== "podcast";
  if (filter === "podcasts") return song.kind === "podcast" && !isNews(song);
  if (filter === "news") return isNews(song);
  return true;
}

/** Whether a song or episode has `query` in its title, chorus or lyrics. */
function matches(song: Song, query: string): boolean {
  const needle = query.trim().toLocaleLowerCase();
  if (needle === "") return true;
  const hay = [song.title, song.chorusPl, song.chorusEn, ...song.sections.flatMap((s) => s.lines.flatMap((l) => [l.pl, l.en]))];
  return hay.some((text) => text.toLocaleLowerCase().includes(needle));
}

function plays(song: Song): number {
  return song.tracks.reduce((sum, track) => sum + track.playCount, 0);
}

/** When it last played; never played comes first among the unheard. */
function lastPlayed(song: Song): number {
  return Math.max(-1, ...song.tracks.map((track) => track.lastPlayedAt ?? -1));
}

function ordered(songs: Song[], order: Order): Song[] {
  const list = [...songs];
  if (order === "played") list.sort((a, b) => plays(b) - plays(a) || b.createdAt - a.createdAt);
  else if (order === "unheard") list.sort((a, b) => lastPlayed(a) - lastPlayed(b) || b.createdAt - a.createdAt);
  else list.sort((a, b) => b.createdAt - a.createdAt);
  return list;
}

/**
 * Today's news with one tap: plays today's episode, shows it while it is
 * being made, or makes it (in the radio's format) when there is none.
 */
// Spec: POD-11
function TodaysNews({
  songs,
  canMake,
  onOpen,
  onMade,
}: {
  songs: Song[] | null;
  canMake: boolean;
  onOpen: (songId: SongId) => void;
  onMade: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const player = usePlayer();
  const today = startOfToday();
  const episode = (songs ?? [])
    .filter((song) => isNews(song) && song.createdAt >= today && song.status !== "failed")
    .sort((a, b) => b.createdAt - a.createdAt)[0];
  const take = episode && episode.status === "ready" ? libraryQueue([episode])[0] : undefined;
  const current = take !== undefined && currentItem(player)?.track?.id === take.track.id;
  // Today's last try, if it could not be made: the row says why.
  // Spec: POD-11, counsel.AGT-4
  const failed = (songs ?? [])
    .filter((song) => isNews(song) && song.createdAt >= today && song.status === "failed")
    .sort((a, b) => b.createdAt - a.createdAt)[0];

  async function make() {
    setBusy(true);
    try {
      await api.newsToday();
      onMade();
    } catch (cause) {
      toast(errorMessage(cause), "error");
    } finally {
      setBusy(false);
    }
  }

  let subtitle: string;
  let onClick: (() => void) | undefined;
  let trailing: ReactNode = null;
  if (take) {
    subtitle = `${take.song.title} · ${formatTime(take.track.duration)}`;
    onClick = () => (current ? toggle() : playQueue([take], 0, { source: { source: "library" } }));
    trailing = current && player.playing ? <PlayerIcon.pause size={20} /> : <PlayerIcon.play size={20} />;
  } else if (episode) {
    subtitle = making(episode);
    onClick = () => onOpen(episode.id);
    trailing = <Spinner />;
  } else if (busy) {
    subtitle = "Starting…";
    trailing = <Spinner />;
  } else if (failed) {
    subtitle = `Couldn't be made: ${failed.error ?? "no reason was given"}${canMake ? " — tap to try again" : ""}`;
    onClick = canMake ? () => void make() : () => onOpen(failed.id);
    trailing = <Badge tone="crimson">Failed</Badge>;
  } else {
    subtitle = canMake ? "Make today's episode — ready in a few minutes" : "Needs the OpenRouter key";
    onClick = canMake ? () => void make() : undefined;
  }
  return (
    <List>
      <ListItem
        leading={take ? <TrackCover item={take} size={44} /> : <Cover fileId={null} size={44} />}
        title="Today's news"
        subtitle={subtitle}
        selected={current}
        onClick={onClick}
        trailing={trailing}
        chevron={false}
      />
    </List>
  );
}

/**
 * The library: search, narrow and order it; what is being made sits above
 * it and what failed is gathered in one row; earlier news is folded away.
 */
// Spec: SONG-13, SONG-14, SONG-15
function SongList({
  songs,
  selecting,
  onSelecting,
  onOpen,
  onCompose,
  onDeleted,
  onError,
}: {
  songs: Song[] | null;
  selecting: boolean;
  onSelecting: (selecting: boolean) => void;
  onOpen: (songId: SongId) => void;
  onCompose?: () => void;
  onDeleted: () => void;
  onError: (message: string) => void;
}) {
  const [selected, setSelected] = useState<Set<SongId>>(new Set());
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [order, setOrder] = useState<Order>("newest");
  const [showFailed, setShowFailed] = useState(false);

  if (songs === null) return <Spinner />;
  if (songs.length === 0) {
    return (
      <List>
        <EmptyState
          icon="🎵"
          title="No songs yet"
          action={
            onCompose ? (
              <Button variant="primary" size="sm" onClick={onCompose}>
                Make a song
              </Button>
            ) : undefined
          }
        >
          Make one with +, or ask the tutor for a song about anything.
        </EmptyState>
      </List>
    );
  }

  const today = startOfToday();
  const searching = query.trim() !== "";
  const todaysNews = (song: Song) => isNews(song) && song.createdAt >= today;
  // Today's news has its own row above (POD-11).
  const beingMade = songs.filter((song) => song.status === "generating" && !todaysNews(song));
  const failed = songs.filter((song) => song.status === "failed");
  const ready = songs.filter((song) => song.status === "ready" && song.tracks.length > 0);
  // Earlier news folds into one row, unless it is asked for or searched.
  const foldNews = filter === "all" && !searching;
  const earlierNews = foldNews ? ready.filter((song) => isNews(song) && !todaysNews(song)) : [];
  const shown = ordered(
    ready.filter(
      (song) => fitsFilter(song, filter) && matches(song, query) && !(foldNews && isNews(song) && !todaysNews(song)),
    ),
    order,
  );
  const queue = libraryQueue(shown);

  function pick(songId: SongId) {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(songId)) next.delete(songId);
      else next.add(songId);
      return next;
    });
  }

  function stop() {
    onSelecting(false);
    setSelected(new Set());
  }

  const noun = filter === "songs" ? "song" : filter === "all" ? "item" : "episode";
  const at = ORDERS.findIndex((option) => option.value === order);
  const orderLabel = ORDERS[at]?.label ?? "";
  const nextOrder = ORDERS[(at + 1) % ORDERS.length];

  return (
    <Stack gap={4}>
      {beingMade.length > 0 && !selecting ? (
        <Section title="Being made">
          <List>
            {beingMade.map((song) => (
              <ListItem
                key={song.id}
                leading={<Cover fileId={null} size={48} />}
                title={song.title}
                subtitle={making(song)}
                trailing={<Spinner />}
                onClick={() => onOpen(song.id)}
              />
            ))}
          </List>
        </Section>
      ) : null}

      <Stack gap={2}>
        <input
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="Search titles, choruses and lyrics"
          aria-label="Search the library"
        />
        <ChoiceRow>
          {FILTERS.map((option) => (
            <Choice key={option.value} selected={filter === option.value} onClick={() => setFilter(option.value)}>
              {option.label}
            </Choice>
          ))}
        </ChoiceRow>
      </Stack>

      {selecting ? null : <PlayButtons queue={queue} source={{ source: "library" }} />}

      <Section
        title={selecting ? `${selected.size} selected` : plural(shown.length, noun)}
        action={
          selecting ? (
            <Inline gap={1}>
              <Button
                variant="plain"
                size="sm"
                onClick={() =>
                  setSelected(selected.size === shown.length ? new Set() : new Set(shown.map((s) => s.id)))
                }
              >
                {selected.size === shown.length ? "None" : "All"}
              </Button>
              <Button variant="plain" size="sm" onClick={stop}>
                Done
              </Button>
            </Inline>
          ) : (
            <Inline gap={1}>
              <Button
                variant="plain"
                size="sm"
                icon={<SortIcon />}
                label={`Ordered: ${orderLabel}. Order by ${nextOrder.label.toLowerCase()}`}
                onClick={() => setOrder(nextOrder.value)}
              >
                {orderLabel}
              </Button>
              <Button variant="plain" size="sm" onClick={() => onSelecting(true)}>
                Select
              </Button>
            </Inline>
          )
        }
      >
        <List stagger>
          {shown.length === 0 ? (
            <ListEmpty>{searching ? `Nothing matches “${query.trim()}”.` : `No ${noun}s here yet.`}</ListEmpty>
          ) : null}
          {shown.map((song) => {
            if (selecting) {
              const checked = selected.has(song.id);
              return (
                <ListItem
                  key={song.id}
                  leading={
                    <Inline gap={3}>
                      <span className="check" data-checked={checked}>
                        {checked ? <CheckIcon /> : null}
                      </span>
                      <Cover fileId={song.tracks[0]?.imageFileId ?? null} size={48} />
                    </Inline>
                  }
                  title={song.title}
                  subtitle={describe(song)}
                  selected={checked}
                  chevron={false}
                  onClick={() => pick(song.id)}
                />
              );
            }
            const index = queue.findIndex((item) => item.song.id === song.id);
            const item = queue[index];
            if (!item) return null;
            return (
              <TrackRow
                key={song.id}
                item={item}
                subtitle={`${describe(song)} · ${formatTime(item.track.duration)}`}
                onPlay={() => playQueue(queue, index, { source: { source: "library" } })}
                trailing={
                  <IconButton icon={<MoreIcon />} label={`More about ${song.title}`} onClick={() => onOpen(song.id)} />
                }
              />
            );
          })}
          {earlierNews.length > 0 && !selecting ? (
            <ListItem
              title="Earlier news"
              subtitle={plural(earlierNews.length, "episode")}
              onClick={() => setFilter("news")}
            />
          ) : null}
          {failed.length > 0 && !selecting ? (
            <ListItem
              title="Couldn't be made"
              subtitle={showFailed ? "Open one to try again or delete it" : plural(failed.length, "item")}
              trailing={<Badge tone="crimson">{failed.length}</Badge>}
              chevron={false}
              onClick={() => setShowFailed(!showFailed)}
            />
          ) : null}
          {showFailed && !selecting
            ? failed.map((song) => (
                <ListItem
                  key={song.id}
                  leading={<Cover fileId={null} size={48} />}
                  title={song.title}
                  subtitle={song.error ?? "Could not be made"}
                  onClick={() => onOpen(song.id)}
                />
              ))
            : null}
        </List>
      </Section>

      {selecting && selected.size > 0 ? (
        <div className="select-bar">
          <div className="grow">
            <ConfirmButton
              label={`Delete ${plural(selected.size, noun)}`}
              confirmLabel="Delete"
              wide
              onConfirm={async () => {
                try {
                  for (const songId of selected) await api.songDelete(songId);
                  stop();
                } catch (cause) {
                  onError(errorMessage(cause));
                } finally {
                  onDeleted();
                }
              }}
            />
          </div>
        </div>
      ) : null}
    </Stack>
  );
}

function SongPage({
  song,
  library,
  onChanged,
  onDeleted,
  onMessage,
  onPractise,
  onRead,
}: {
  song: Song;
  /** Every song, so a take plays on into the next song — not the other take. */
  library: Song[];
  onChanged: () => void;
  onDeleted: () => void;
  onMessage: (message: string, isError?: boolean) => void;
  /** Opens (or makes) the song's listening lesson. */
  onPractise: () => void;
  /** Opens one of an episode's articles in the reader. */
  onRead: (source: WikiSource) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState<TrackId | null>(null);
  const exporter = useTrackExport(onMessage);
  const player = usePlayer();
  const playingId = currentItem(player)?.track?.id ?? null;
  const takes: TakeItem[] = song.tracks.map((track) => ({ song, track }));
  const podcast = song.kind === "podcast";

  async function act(action: () => Promise<unknown>, after: () => void = onChanged) {
    setBusy(true);
    try {
      await action();
      after();
    } catch (cause) {
      onMessage(errorMessage(cause), true);
    } finally {
      setBusy(false);
    }
  }

  function play(item: TakeItem) {
    if (item.track.id === playingId) {
      toggle();
      return;
    }
    const queue = libraryQueue(library, item.track);
    const start = queue.findIndex((entry) => entry.track.id === item.track.id);
    playQueue(start >= 0 ? queue : [item], Math.max(0, start), { source: { source: "song" } });
  }

  return (
    <>
      <div className="song-head">
        <Cover fileId={song.tracks[0]?.imageFileId ?? null} size={112} />
        <Stack gap={1} className="grow">
          <h2>{song.title}</h2>
          <Text weight="bold" tone="polish" selectable>
            {podcast ? song.chorusPl : `„${song.chorusPl}”`}
          </Text>
          <Text variant="small" tone="dim">
            {song.chorusEn}
          </Text>
        </Stack>
      </div>

      {song.status === "failed" ? (
        <Stack gap={3}>
          {song.error ? <Banner tone="error">{song.error}</Banner> : null}
          <Button
            variant="primary"
            wide
            loading={busy}
            onClick={() => act(() => (podcast ? api.podcastRerender(song.id) : api.songRetry(song.id)))}
          >
            Try again
          </Button>
        </Stack>
      ) : null}
      {song.status === "generating" ? (
        <Banner tone="info">
          {podcast
            ? song.sections.length === 0
              ? "Writing the script — then each sentence is read aloud. A few minutes; you can leave meanwhile."
              : "Recording — each sentence is read aloud and joined. You can leave meanwhile."
            : "Suno is singing — this usually takes 2–4 minutes."}
        </Banner>
      ) : null}

      {takes.length > 0 ? (
        <Section title={podcast ? "Episode" : "Takes"}>
          <List>
            {takes.map((item) => {
              const current = item.track.id === playingId;
              return (
                <ListItem
                  key={item.track.id}
                  selected={current}
                  leading={
                    <IconButton
                      variant="primary"
                      size="sm"
                      icon={current && player.playing ? <PlayerIcon.pause size={16} /> : <PlayerIcon.play size={16} />}
                      label={
                        current && player.playing
                          ? "Pause"
                          : podcast
                            ? "Play the episode"
                            : `Play take ${item.track.ord + 1}`
                      }
                      onClick={() => play(item)}
                    />
                  }
                  title={podcast ? "Play the episode" : `Take ${item.track.ord + 1}`}
                  subtitle={`${formatTime(item.track.duration)} · played ${item.track.playCount}×`}
                  onClick={() => play(item)}
                  chevron={false}
                  trailing={
                    <>
                      <IconButton
                        icon={<PlayerIcon.addToPlaylist />}
                        label="Add to playlist"
                        onClick={() => setAdding(item.track.id)}
                      />
                      {exporter.canShare ? (
                        <IconButton
                          icon={<PlayerIcon.share />}
                          label="Share"
                          loading={exporter.busy === "share"}
                          disabled={exporter.busy !== null}
                          onClick={() => exporter.share(item)}
                        />
                      ) : null}
                      <IconButton
                        icon={<PlayerIcon.download />}
                        label={podcast ? "Save audio" : "Save MP3"}
                        loading={exporter.busy === "save"}
                        disabled={exporter.busy !== null}
                        onClick={() => exporter.save(item)}
                      />
                    </>
                  }
                />
              );
            })}
          </List>
        </Section>
      ) : null}

      {song.status === "ready" ? (
        <Section title="Practise">
          <List>
            <ListItem
              leading={<SpeakerIcon />}
              title="Listen and answer questions"
              subtitle="A listening lesson: the examiner asks about what you heard"
              onClick={onPractise}
            />
          </List>
        </Section>
      ) : null}

      {podcast ? <PodcastSound song={song} onChanged={onChanged} /> : null}

      {podcast ? <EpisodeSources song={song} onRead={onRead} /> : null}

      <Section title={podcast ? "Script" : "Lyrics"}>
        <Lyrics sections={song.sections} parts={podcast} />
        {podcast ? (
          <Text variant="caption" tone="faint" clamp={2}>
            {song.chorusEn}
          </Text>
        ) : (
          <Text variant="caption" tone="faint" clamp={2}>
            Style: {song.style}
          </Text>
        )}
      </Section>

      <Section title="Manage">
        <Stack gap={3}>
          {takes.length > 1
            ? takes.map((item) => (
                <ConfirmButton
                  key={item.track.id}
                  label={`Remove take ${item.track.ord + 1}`}
                  confirmLabel="Remove"
                  question={`Remove take ${item.track.ord + 1}? The other take stays.`}
                  wide
                  onConfirm={() => act(() => api.songTrackDelete(item.track.id))}
                />
              ))
            : null}
          <ConfirmButton
            label={podcast ? "Delete episode" : "Delete song"}
            confirmLabel="Delete"
            question={
              podcast
                ? "Delete the episode and its audio? It also leaves your playlists, and its listening lesson goes too."
                : "Delete the song and all its takes? It also leaves your playlists, and its listening lesson goes too."
            }
            wide
            onConfirm={() => act(() => api.songDelete(song.id), onDeleted)}
          />
        </Stack>
      </Section>

      {adding !== null ? (
        <AddToPlaylist trackId={adding} onClose={() => setAdding(null)} onDone={(text) => onMessage(text)} />
      ) : null}
    </>
  );
}

// ------------------------------------------------------------------ playlists

function playlistItems(playlist: Playlist, tracks: Map<TrackId, TakeItem>) {
  return playlist.entries
    .map((entry) => ({ entry, item: tracks.get(entry.trackId) }))
    .filter((row): row is { entry: (typeof playlist.entries)[number]; item: TakeItem } => Boolean(row.item));
}

function PlaylistList({
  playlists,
  tracks,
  current,
  onOpen,
  onCreated,
  onError,
}: {
  playlists: Playlist[] | null;
  tracks: Map<TrackId, TakeItem>;
  /** The playlist open beside the list (wide windows). */
  current?: PlaylistId;
  onOpen: (playlistId: PlaylistId) => void;
  onCreated: (playlist: Playlist) => void;
  onError: (message: string) => void;
}) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);

  async function create() {
    if (!name.trim()) return;
    setBusy(true);
    try {
      onCreated(await api.playlistCreate(name));
      setName("");
    } catch (cause) {
      onError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Stack gap={4}>
      <div className="composer">
        <input
          value={name}
          placeholder="New playlist name"
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => event.key === "Enter" && void create()}
        />
        <Button variant="primary" loading={busy} disabled={!name.trim()} onClick={create}>
          Create
        </Button>
      </div>
      {playlists === null ? (
        <Spinner />
      ) : playlists.length === 0 ? (
        <List>
          <EmptyState icon="🎧" title="No playlists yet">
            Name one above, or use “Add to playlist” on a song.
          </EmptyState>
        </List>
      ) : (
        <List>
          {playlists.map((playlist) => {
            const items = playlistItems(playlist, tracks);
            const seconds = items.reduce((sum, row) => sum + row.item.track.duration, 0);
            return (
              <ListItem
                key={playlist.id}
                leading={<Cover fileId={items[0]?.item.track.imageFileId ?? null} size={48} />}
                title={playlist.name}
                subtitle={`${plural(items.length, "song")}${seconds > 0 ? ` · ${formatTime(seconds)}` : ""}`}
                selected={playlist.id === current}
                onClick={() => onOpen(playlist.id)}
              />
            );
          })}
        </List>
      )}
    </Stack>
  );
}

function PlaylistPage({
  playlist,
  tracks,
  onChanged,
  onDeleted,
  onError,
}: {
  playlist: Playlist;
  tracks: Map<TrackId, TakeItem>;
  onChanged: (playlist: Playlist) => void;
  onDeleted: () => void;
  onError: (message: string) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(playlist.name);
  const rows = playlistItems(playlist, tracks);
  const queue = rows.map((row) => row.item);

  async function act(action: () => Promise<Playlist>) {
    try {
      onChanged(await action());
    } catch (cause) {
      onError(errorMessage(cause));
    }
  }

  return (
    <>
      <PlayButtons queue={queue} source={{ source: "playlist", playlistId: playlist.id }} />

      <Section title={plural(rows.length, "song")}>
        {rows.length === 0 ? (
          <List>
            <EmptyState icon="🎧" title="Empty playlist">
              Open a song and use “Add to playlist” to put a take here.
            </EmptyState>
          </List>
        ) : (
          <List>
            {rows.map(({ entry, item }, index) => (
              <TrackRow
                key={entry.id}
                item={item}
                subtitle={`Take ${item.track.ord + 1} · ${formatTime(item.track.duration)}`}
                onPlay={() => playQueue(queue, index, { source: { source: "playlist", playlistId: playlist.id } })}
                trailing={
                  <>
                    <IconButton
                      size="sm"
                      icon={<ArrowUpIcon />}
                      label="Move up"
                      disabled={index === 0}
                      onClick={() => act(() => api.playlistMove(playlist.id, entry.id, -1))}
                    />
                    <IconButton
                      size="sm"
                      icon={<ArrowDownIcon />}
                      label="Move down"
                      disabled={index === rows.length - 1}
                      onClick={() => act(() => api.playlistMove(playlist.id, entry.id, 1))}
                    />
                    <IconButton
                      size="sm"
                      icon={<CloseIcon />}
                      label="Remove from playlist"
                      onClick={() => act(() => api.playlistRemove(playlist.id, entry.id))}
                    />
                  </>
                }
              />
            ))}
          </List>
        )}
      </Section>

      <Section title="Manage">
        <Stack gap={3}>
          {editing ? (
            <div className="composer">
              <input value={name} onChange={(event) => setName(event.target.value)} />
              <Button
                variant="primary"
                disabled={!name.trim()}
                onClick={async () => {
                  await act(() => api.playlistRename(playlist.id, name));
                  setEditing(false);
                }}
              >
                Save
              </Button>
            </div>
          ) : (
            <Button wide onClick={() => setEditing(true)}>
              Rename playlist
            </Button>
          )}
          <ConfirmButton
            label="Delete playlist"
            confirmLabel="Delete"
            question="Delete this playlist? Its songs stay in your library."
            wide
            onConfirm={async () => {
              try {
                await api.playlistDelete(playlist.id);
                onDeleted();
              } catch (cause) {
                onError(errorMessage(cause));
              }
            }}
          />
        </Stack>
      </Section>
    </>
  );
}
