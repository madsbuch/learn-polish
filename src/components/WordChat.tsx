import { useCallback, useEffect, useRef, useState } from "react";

import { Banner, Inline, Sheet, Text, Typing } from "../design";
import { logEvent } from "../lib/learnLog";
import { api, errorMessage } from "../lib/api";
import { useTutorJob } from "../lib/tutorJob";
import type { ChatMessage, ConversationId } from "../lib/schemas";
import { Composer } from "./Composer";
import { Markdown } from "./Markdown";

/** What a word's conversation needs to be opened: the item, its Polish, and its meaning. */
export interface TalkSubject {
  itemKind: string;
  itemId: string;
  /** The Polish, shown as the sheet's title. */
  title: string;
  /** For a line of a conversation ("line"): what it means; for a word of a song ("lyric") or a story ("story"): its line. */
  meaning?: string;
}

/**
 * The conversation about a word or sentence: opened (or found) on mount, its
 * history, the tutor's reply as it is written, and sending. It is an
 * ordinary tutor conversation, tagged "word" — saved, listed in the Tutor
 * tab, and carried on the next time the same word is talked about. The tutor
 * writes in the background, so leaving loses nothing.
 */
export function useWordTalk({ itemKind, itemId, title, meaning }: TalkSubject, open = true) {
  const [conversationId, setConversationId] = useState<ConversationId | null>(null);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  /** Messages sent from here, which rise into place (not the history). */
  const sent = useRef(new Set<ChatMessage["id"]>());
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const job = useTutorJob(conversationId);
  const endRef = useRef<HTMLDivElement>(null);

  // Open (or find) the conversation about this word, once `open` (it may
  // start the tutor writing).
  const opened = useRef(false);
  useEffect(() => {
    if (opened.current || !open) return;
    opened.current = true;
    logEvent({ kind: "talk_opened", itemKind, itemId: itemId.startsWith("wd_") || itemId.startsWith("sn_") ? itemId : undefined, details: { word: title.slice(0, 80) } });
    api
      .tutorTalkAbout(itemKind, itemId, itemKind === "line" || itemKind === "lyric" || itemKind === "story" ? title : undefined, meaning)
      .then((talk) => {
        if (!talk.existing) job.begin();
        setConversationId(talk.conversationId);
      })
      .catch((cause) => setError(errorMessage(cause)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const load = useCallback(() => {
    if (conversationId === null) return;
    api
      .tutorHistory(conversationId)
      .then(setMessages)
      .catch((cause) => setError(errorMessage(cause)));
  }, [conversationId]);

  useEffect(load, [load, job.finished]);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [messages, job.text]);
  // The keyboard opening makes the box shorter: keep the newest in view.
  useEffect(() => {
    const keep = () => endRef.current?.scrollIntoView({ block: "end" });
    window.addEventListener("resize", keep);
    return () => window.removeEventListener("resize", keep);
  }, []);

  async function send(text: string) {
    const message = text.trim();
    if (!message || job.working || conversationId === null) return;
    setDraft("");
    job.begin();
    try {
      const started = await api.tutorSend(message, conversationId);
      sent.current.add(started.message.id);
      setMessages((current) => [...current, started.message]);
    } catch (cause) {
      job.cancel();
      setDraft(message);
      setError(errorMessage(cause));
    }
  }

  // The opening "Let's talk about …" is the app's, not the learner's: not shown.
  const shown = messages[0]?.role === "user" ? messages.slice(1) : messages;

  return { shown, sent, draft, setDraft, error, job, endRef, send, ready: conversationId !== null };
}

export type WordTalk = ReturnType<typeof useWordTalk>;

/** The conversation's messages, and the tutor's reply as it is written. */
export function WordTalkMessages({ talk }: { talk: WordTalk }) {
  const { job } = talk;
  return (
    <div className="chat word-chat">
      {talk.shown.map((message) => (
        <div
          key={message.id}
          className="msg selectable"
          data-role={message.role}
          data-fresh={talk.sent.current.has(message.id) || undefined}
        >
          {message.role === "assistant" ? <Markdown text={message.content} /> : message.content}
        </div>
      ))}
      {job.working ? (
        <div className="msg" data-role="assistant" data-fresh>
          {job.text ? (
            <div>
              <Markdown text={job.text} />
              <span className="caret" />
            </div>
          ) : (
            <Inline gap={2}>
              <Typing />
              <Text variant="small" tone="faint">
                {job.status ?? "Thinking…"}
              </Text>
            </Inline>
          )}
        </div>
      ) : null}
      <div ref={talk.endRef} />
    </div>
  );
}

/** The conversation's message box, with what went wrong above it. */
export function WordTalkComposer({ talk }: { talk: WordTalk }) {
  return (
    <>
      {talk.error || talk.job.error ? <Banner tone="error">{talk.error ?? talk.job.error}</Banner> : null}
      <Composer
        draft={talk.draft}
        setDraft={talk.setDraft}
        placeholder="Try it, or ask about it"
        canSend={!talk.job.working && talk.ready}
        onSend={(text) => void talk.send(text)}
      />
      <span className="sheet-note">
        <Text variant="small" tone="faint" align="center" as="div">
          Saved in the Tutor tab, under Words.
        </Text>
      </span>
    </>
  );
}

/**
 * A chat with the tutor about a word or sentence just practised, in a sheet:
 * how it is really used, and the learner trying it out (`useWordTalk`).
 */
export function WordChat({ onClose, ...subject }: TalkSubject & { onClose: () => void }) {
  const talk = useWordTalk(subject);
  return (
    <Sheet title={subject.title} onClose={onClose} footer={<WordTalkComposer talk={talk} />}>
      <WordTalkMessages talk={talk} />
    </Sheet>
  );
}
