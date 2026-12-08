import { useEffect, useRef, useState } from "react";

import { Button, Section, Text } from "../design";
import { api, errorMessage } from "../lib/api";
import { fileUrl } from "../lib/files";
import { toast } from "../lib/toast";
import type { LessonDetail, WordId } from "../lib/schemas";
import { SpeakButton } from "./ui";
import { onEvent } from "../lib/events";
import { LessonChangedSchema } from "../lib/schemas";

/**
 * A picture lesson's pictures, one per word; each opens its word's page. The
 * missing ones can be drawn. Pictures arrive one by one as they are drawn in
 * the background, and the lesson reloads with each.
 */
export function WordPictures({
  lesson,
  onChanged,
  onOpenWord,
}: {
  lesson: LessonDetail;
  onChanged: () => void;
  onOpenWord: (wordId: WordId) => void;
}) {
  const words = lesson.wordPictures;
  const missing = words.filter((w) => w.image === null).length;
  const [busy, setBusy] = useState(false);
  const [waiting, setWaiting] = useState(false);

  const changed = useRef(onChanged);
  changed.current = onChanged;
  useEffect(() => {
    const off = onEvent(LessonChangedSchema, "pictures://word", (event) => {
      if (event.payload.lessonId === lesson.id) changed.current();
    });
    return () => {
      void off.then((stop) => stop());
    };
  }, [lesson.id]);

  if (words.length === 0) return null;

  async function addAll() {
    setBusy(true);
    try {
      const count = await api.lessonAddPictures(lesson.id);
      setWaiting(count > 0);
      toast(
        count > 0
          ? `Drawing ${count} picture${count === 1 ? "" : "s"} — they appear here as they are done.`
          : "Every word has its picture.",
      );
    } catch (cause) {
      toast(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Section
      title={`${words.length} pictures`}
      info={
        <p>
          Each object is drawn once, in the same style, and kept on this device. Tap a picture to hear, write and say
          its word on its own page.
        </p>
      }
      action={
        missing > 0 ? (
          <Button size="sm" loading={busy} onClick={addAll}>
            {`Draw ${missing} missing`}
          </Button>
        ) : undefined
      }
    >
      <div className="word-pictures">
        {words.map((w) => (
          <div key={w.wordId} className="word-picture">
            {/* The whole tile but its speaker opens the word's page. */}
            {/* Spec: WPR-1 */}
            <button className="word-picture-open" aria-label={`${w.word}: practise it`} onClick={() => onOpenWord(w.wordId)}>
              {w.image !== null ? (
                <img src={fileUrl(w.image)} alt={w.meaning} />
              ) : (
                <span className="word-picture-empty">
                  <Text variant="caption" tone="faint">
                    {waiting ? "Being drawn…" : "Not drawn yet"}
                  </Text>
                </span>
              )}
              <span className="word-picture-name">
                <Text variant="small" weight="bold">
                  {w.word}
                </Text>
              </span>
            </button>
            <span className="word-picture-speak">
              <SpeakButton text={w.word} size="sm" />
            </span>
          </div>
        ))}
      </div>
    </Section>
  );
}
