import { Cover } from "./Cover";
import { PlayerIcon } from "./icons";
import { IconButton } from "../design";
import { currentItem, itemTitle, toggle, usePlayer } from "../lib/player";

/**
 * What plays, at the foot of the rail on a wide window: its cover and title
 * open the player, and a button plays or pauses it. Nothing while nothing is
 * queued; hidden below the rail's width, where the Music tab says it.
 */
// Spec: SHELL-28
export function NavPlayer({ onOpen }: { onOpen: () => void }) {
  const player = usePlayer();
  const item = currentItem(player);
  if (!item) return null;
  const title = item.bridge ? "Radio" : itemTitle(item).title;
  return (
    <div className="nav-player">
      <button className="nav-player__open" aria-label={`Open the player: ${title}`} onClick={onOpen}>
        <Cover fileId={item.track?.imageFileId ?? null} size={48} />
        <span className="nav-player__title">{title}</span>
      </button>
      <IconButton
        size="sm"
        icon={player.playing ? <PlayerIcon.pause size={18} /> : <PlayerIcon.play size={18} />}
        label={player.playing ? "Pause" : "Play"}
        onClick={toggle}
      />
    </div>
  );
}

/** Sound bars: something plays (the Music tab's icon). */
// Spec: SHELL-27
export function SoundBars() {
  return (
    <span className="sound-bars" aria-hidden="true">
      <i />
      <i />
      <i />
    </span>
  );
}
