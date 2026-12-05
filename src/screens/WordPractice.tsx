import { useEffect, useRef, useState } from "react";

import { DictationDiff, ListenButtons, useSayOnce } from "../components/Listen";
import { SpeakPanel } from "../components/Speak";
import { SpeakButton } from "../components/ui";
import { useWordTalk, WordTalkComposer, WordTalkMessages } from "../components/WordChat";
import {
  Banner,
  Button,
  Card,
  ChoiceRow,
  Choice,
  Field,
  List,
  ListItem,
  Loading,
  Screen,
  Section,
  Segmented,
  Stack,
  Text,
} from "../design";
import { api, errorMessage } from "../lib/api";
import { fileUrl } from "../lib/files";
import { hapticAlmost, hapticRight, hapticWrong } from "../lib/haptics";
import { playAlmost, playCorrect, playWrong } from "../lib/sounds";
import type { LessonId, MetWordDetail, WordAnswered, WordId } from "../lib/schemas";

/*
 * A word's own page (lessons/word.json): one word, practised as often as
 * the learner likes. Hear it, write it (from its meaning or from hearing
 * it), say it, and talk about it with the tutor in the word's one
 * conversation. Answers are logged; they move no check-in and pay no XP.
 */

type Part = "hear" | "write" | "say" | "talk";
type From = "copy" | "meaning" | "hearing";

const PARTS: { value: Part; label: string }[] = [
  { value: "hear", label: "Hear" },
  { value: "write", label: "Write" },
  { value: "say", label: "Say" },
  { value: "talk", label: "Talk" },
];

export function WordPractice({
  wordId,
  onBack,
  onOpenLesson,
  onOpenAnswers,
}: {
  wordId: WordId;
  onBack: () => void;
  onOpenLesson: (id: LessonId) => void;
  /** The word's answers and mistakes, under Progress. */
  onOpenAnswers: () => void;
}) {
  const [detail, setDetail] = useState<MetWordDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [part, setPart] = useState<Part>("hear");
  /** Writing from memory, with the answer not yet checked: the word stays hidden. */
  const [hiding, setHiding] = useState(false);
  /** This visit's go at it, for the learning log. */
  const run = useRef(`word:${wordId}:${Date.now()}`);

  useEffect(() => {
    api
      .metWord(wordId)
      .then(setDetail)
      .catch((cause) => setError(errorMessage(cause)));
  }, [wordId]);

  const word = detail?.word;
  // Spec: WPR-5
  const talk = useWordTalk({ itemKind: "word", itemId: wordId, title: word?.pl ?? "" }, part === "talk" && !!word);

  if (!detail || !word) {
    return (
      <Screen title="Word" onBack={onBack} nav={false}>
        {error ? <Banner tone="error">{error}</Banner> : <Loading />}
      </Screen>
    );
  }

  const hidden = part === "write" && hiding;
  return (
    <Screen
      title={hidden ? "Write it" : word.pl}
      // A subtitle on every tab, and the header docked on every tab (Talk
      // docks it for its message box): the header never moves.
      subtitle={hidden ? "Hidden until you check" : word.en}
      onBack={onBack}
      nav={false}
      docked
      info={
        <p>
          Practise this word as often as you like. Your answers here show in Progress, but they don't move its
          check-ins or pay XP: the answer is a tap away, so it isn't recall yet. The conversation is the word's own, the
          same one you reach from a drill, and it is kept in the Tutor tab under Words.
        </p>
      }
      footer={part === "talk" ? <WordTalkComposer talk={talk} /> : undefined}
    >
      <Segmented value={part} options={PARTS} onChange={setPart} />
      {part === "hear" ? <Hear detail={detail} onOpenLesson={onOpenLesson} onOpenAnswers={onOpenAnswers} /> : null}
      {part === "write" ? <Write wordId={wordId} detail={detail} run={run.current} onHiding={setHiding} /> : null}
      {part === "say" ? <Say wordId={wordId} pl={word.pl} en={word.en} run={run.current} /> : null}
      {part === "talk" ? <WordTalkMessages talk={talk} /> : null}
    </Screen>
  );
}

// Spec: WPR-2
function Hear({
  detail,
  onOpenLesson,
  onOpenAnswers,
}: {
  detail: MetWordDetail;
  onOpenLesson: (id: LessonId) => void;
  onOpenAnswers: () => void;
}) {
  const word = detail.word;
  return (
    <>
      <Card>
        <Stack gap={3} align="center">
          {word.image ? <img className="met-picture" src={fileUrl(word.image)} alt={word.en} /> : null}
          <Text variant="display" tone="polish" align="center" selectable>
            {word.pl}
          </Text>
          <Text tone="dim" align="center" selectable>
            {word.en}
          </Text>
          <ListenButtons text={word.pl} />
          {detail.near ? (
            <Text variant="small" tone="dim" align="center">
              Sounds like <strong>{detail.near.pl}</strong> ({detail.near.en})
            </Text>
          ) : null}
        </Stack>
      </Card>
      {detail.examples.length > 0 ? (
        <Section title="In sentences">
          <List>
            {detail.examples.map((example) => (
              <ListItem
                key={example.pl}
                selectable
                title={<Text tone="polish">{example.pl}</Text>}
                subtitle={example.en}
                trailing={<SpeakButton text={example.pl} />}
              />
            ))}
          </List>
        </Section>
      ) : null}
      <Section title="About it">
        <List>
          <ListItem
            title="Your answers and mistakes"
            subtitle={`${word.attempts} answers, ${word.wrong} missed`}
            onClick={onOpenAnswers}
          />
          {detail.lessons.map((lesson) => (
            <ListItem key={lesson.id} title={lesson.title} subtitle="Its lesson" onClick={() => onOpenLesson(lesson.id)} />
          ))}
        </List>
      </Section>
    </>
  );
}

/** Says the word as a round starts, with buttons to hear it again. */
function HearPrompt({ pl, round }: { pl: string; round: number }) {
  useSayOnce(pl, "", `${pl}-${round}`);
  return <ListenButtons text={pl} />;
}

// Spec: WPR-3
function Write({
  wordId,
  detail,
  run,
  onHiding,
}: {
  wordId: WordId;
  detail: MetWordDetail;
  run: string;
  onHiding: (hiding: boolean) => void;
}) {
  const word = detail.word;
  // Copying first: a word is often still being learnt to spell.
  const [from, setFrom] = useState<From>("copy");
  const [typed, setTyped] = useState("");
  const [result, setResult] = useState<WordAnswered | null>(null);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [round, setRound] = useState(0);
  const [tally, setTally] = useState({ right: 0, tries: 0 });
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    onHiding(from !== "copy" && result === null);
    return () => onHiding(false);
  }, [from, result, onHiding]);

  async function check() {
    if (checking || result || typed.trim() === "") return;
    setChecking(true);
    setError(null);
    try {
      const answer = await api.wordPracticeAnswer({
        wordId,
        mode: from === "copy" ? "copy" : from === "meaning" ? "type" : "dictation",
        given: typed,
        run,
      });
      setResult(answer);
      setTally((t) => ({ right: t.right + (answer.correct ? 1 : 0), tries: t.tries + 1 }));
      if (answer.correct) {
        playCorrect();
        hapticRight();
      } else if (answer.almost) {
        playAlmost();
        hapticAlmost();
      } else {
        playWrong();
        hapticWrong();
      }
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setChecking(false);
    }
  }

  function again(next: From = from) {
    setFrom(next);
    setTyped("");
    setResult(null);
    setRound((r) => r + 1);
    window.setTimeout(() => input.current?.focus(), 0);
  }

  return (
    <>
      <ChoiceRow>
        <Choice selected={from === "copy"} onClick={() => again("copy")}>
          Copy it
        </Choice>
        <Choice selected={from === "meaning"} onClick={() => again("meaning")}>
          From its meaning
        </Choice>
        <Choice selected={from === "hearing"} onClick={() => again("hearing")}>
          From hearing it
        </Choice>
      </ChoiceRow>
      <div className="prompt-card">
        {from === "copy" ? (
          <>
            <Text variant="display" tone="polish" selectable>
              {word.pl}
            </Text>
            <Text variant="caption" tone="faint">
              {word.en}
            </Text>
            <SpeakButton text={word.pl} size="sm" />
          </>
        ) : from === "meaning" ? (
          <Text variant="display">{word.en}</Text>
        ) : (
          <HearPrompt pl={word.pl} round={round} />
        )}
      </div>
      <Field
        label="Your answer"
        hint={
          from === "copy"
            ? "Copy it letter for letter, Polish letters too: a missing one is marked."
            : 'Polish letters are optional — "czesc" counts as "cześć".'
        }
      >
        <input
          ref={input}
          value={typed}
          placeholder="Type here"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          disabled={result !== null}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            event.preventDefault();
            if (result) again();
            else void check();
          }}
        />
      </Field>
      {error ? <Banner tone="error">{error}</Banner> : null}
      {result ? (
        <div className="verdict pop" data-correct={result.correct} data-almost={result.almost || undefined}>
          <Text weight="bold">{result.correct ? "Dobrze! ✓" : result.almost ? "Almost!" : "Not quite"}</Text>
          <Text variant="headline" tone="polish" selectable>
            {result.expected}
          </Text>
          <Text variant="small" tone="dim" selectable>
            {word.en}
          </Text>
          {!result.correct || result.words.some((w) => w.status === "accents") ? (
            <DictationDiff words={result.words} />
          ) : null}
        </div>
      ) : null}
      {result ? (
        <Button variant="primary" size="lg" wide onClick={() => again()}>
          Write it again
        </Button>
      ) : (
        <Button variant="primary" size="lg" wide disabled={checking || typed.trim() === ""} onClick={() => void check()}>
          Check
        </Button>
      )}
      {tally.tries > 0 ? (
        <Text variant="caption" tone="faint" align="center" as="div">
          {tally.right} of {tally.tries} right this time
        </Text>
      ) : null}
    </>
  );
}

// Spec: WPR-4
function Say({ wordId, pl, en, run }: { wordId: WordId; pl: string; en: string; run: string }) {
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <div className="prompt-card">
        <Text variant="display" tone="polish" selectable>
          {pl}
        </Text>
        <Text variant="caption" tone="faint">
          {en}
        </Text>
      </div>
      {error ? <Banner tone="error">{error}</Banner> : null}
      <SpeakPanel
        expected={pl}
        locked={false}
        onBest={() => undefined}
        onGo={(attempt) => {
          api
            .wordPracticeAnswer({ wordId, mode: "say", given: attempt.heard, run })
            .catch((cause) => setError(errorMessage(cause)));
        }}
      />
    </>
  );
}
