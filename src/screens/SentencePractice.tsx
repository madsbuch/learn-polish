import { useEffect, useRef, useState } from "react";

import { ListenButtons } from "../components/Listen";
import { useWordTalk, WordTalkComposer, WordTalkMessages } from "../components/WordChat";
import { Banner, Card, List, ListItem, Loading, Screen, Section, Segmented, Stack, Text } from "../design";
import { api, errorMessage } from "../lib/api";
import type { LessonId, SentenceDetail, SentenceId, WordId } from "../lib/schemas";
import { Say, Write, type WriteMode } from "./WordPractice";

/*
 * A sentence's own page (lessons/sentence.json): one sentence, practised as
 * often as the learner likes, as a word is on its page. Hear it, write it
 * (copied, from its meaning, from hearing it), say it, and talk about it in
 * the sentence's one conversation. Its words open their own pages.
 */

type Part = "hear" | "write" | "say" | "talk";

const PARTS: { value: Part; label: string }[] = [
  { value: "hear", label: "Hear" },
  { value: "write", label: "Write" },
  { value: "say", label: "Say" },
  { value: "talk", label: "Talk" },
];

export function SentencePractice({
  sentenceId,
  onBack,
  onOpenLesson,
  onOpenWord,
  onOpenAnswers,
}: {
  sentenceId: SentenceId;
  onBack: () => void;
  onOpenLesson: (id: LessonId) => void;
  onOpenWord: (id: WordId) => void;
  /** The sentence's answers and mistakes, under Progress. */
  onOpenAnswers: () => void;
}) {
  const [detail, setDetail] = useState<SentenceDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [part, setPart] = useState<Part>("hear");
  /** Writing from memory, with the answer not yet checked: the sentence stays hidden. */
  const [hiding, setHiding] = useState(false);
  /** This visit's go at it, for the learning log. */
  const run = useRef(`sentence:${sentenceId}:${Date.now()}`);

  useEffect(() => {
    api
      .sentencePage(sentenceId)
      .then(setDetail)
      .catch((cause) => setError(errorMessage(cause)));
  }, [sentenceId]);

  // Spec: SPR-5
  const talk = useWordTalk(
    { itemKind: "sentence", itemId: sentenceId, title: detail?.pl ?? "" },
    part === "talk" && !!detail,
  );

  if (!detail) {
    return (
      <Screen title="Sentence" onBack={onBack} nav={false}>
        {error ? <Banner tone="error">{error}</Banner> : <Loading />}
      </Screen>
    );
  }

  // Spec: SPR-6
  const answer = (mode: WriteMode | "say", given: string) =>
    // A sentence has no forms: Write offers them only with a verb's tables.
    mode === "form" || mode === "form-copy"
      ? Promise.reject(new Error("A sentence has no forms."))
      : api.sentencePracticeAnswer({ sentenceId, mode, given, run: run.current });

  const hidden = part === "write" && hiding;
  return (
    <Screen
      title={hidden ? "Write it" : "Sentence"}
      subtitle={hidden ? "Hidden until you check" : detail.lesson.title}
      onBack={onBack}
      nav={false}
      docked
      info={
        <p>
          Practise this sentence as often as you like: write it, send, and write it again. It is checked word by word,
          as a dictation is. The first time you write it from memory on a visit shows in Progress; copies and the goes
          after it are only checked. Nothing here moves a check-in or pays XP. Tap one of its words to practise it on
          its own page. The conversation is the sentence's own, kept in the Tutor tab.
        </p>
      }
      footer={part === "talk" ? <WordTalkComposer talk={talk} /> : undefined}
    >
      <div className="word-parts">
        <Segmented value={part} options={PARTS} onChange={setPart} />
      </div>
      {part === "hear" ? (
        <Hear detail={detail} onOpenLesson={onOpenLesson} onOpenWord={onOpenWord} onOpenAnswers={onOpenAnswers} />
      ) : null}
      {part === "write" ? (
        <Write pl={detail.pl} en={detail.en} sentence answer={answer} onHiding={setHiding} />
      ) : null}
      {part === "say" ? (
        <Say pl={detail.pl} en={detail.en} sentence onSaid={(heard) => answer("say", heard)} />
      ) : null}
      {part === "talk" ? <WordTalkMessages talk={talk} /> : null}
    </Screen>
  );
}

// Spec: SPR-2, SPR-8
function Hear({
  detail,
  onOpenLesson,
  onOpenWord,
  onOpenAnswers,
}: {
  detail: SentenceDetail;
  onOpenLesson: (id: LessonId) => void;
  onOpenWord: (id: WordId) => void;
  onOpenAnswers: () => void;
}) {
  return (
    <>
      <Card>
        <Stack gap={3} align="center">
          <Text variant="headline" tone="polish" align="center" selectable>
            {detail.pl}
          </Text>
          <Text tone="dim" align="center" selectable>
            {detail.en}
          </Text>
          <ListenButtons text={detail.pl} />
        </Stack>
      </Card>
      {detail.words.length > 0 ? (
        <Section title="Its words">
          <List>
            {detail.words.map((word) => (
              <ListItem
                key={`${word.form}-${word.wordId}`}
                title={<Text tone="polish">{word.form}</Text>}
                subtitle={word.form.toLowerCase() === word.pl.toLowerCase() ? word.en : `${word.pl} — ${word.en}`}
                onClick={() => onOpenWord(word.wordId)}
              />
            ))}
          </List>
        </Section>
      ) : null}
      <Section title="About it">
        <List>
          <ListItem
            title="Your answers and mistakes"
            subtitle={`${detail.attempts} answers, ${detail.wrong} missed`}
            onClick={onOpenAnswers}
          />
          <ListItem title={detail.lesson.title} subtitle="Its lesson" onClick={() => onOpenLesson(detail.lesson.id)} />
        </List>
      </Section>
    </>
  );
}
