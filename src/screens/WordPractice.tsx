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
  Inline,
  List,
  ListItem,
  Loading,
  Screen,
  Section,
  Segmented,
  Stack,
  Switch,
  Text,
} from "../design";
import { api, errorMessage } from "../lib/api";
import { fileUrl } from "../lib/files";
import { hapticAlmost, hapticRight, hapticWrong } from "../lib/haptics";
import { playAlmost, playCorrect, playWrong } from "../lib/sounds";
import type { LessonId, MetWordDetail, SentenceId, WordAnswered, WordFormTable, WordId } from "../lib/schemas";

/*
 * A word's own page (lessons/word.json): one word, practised as often as
 * the learner likes. Hear it, write it (from its meaning or from hearing
 * it), say it, and talk about it with the tutor in the word's one
 * conversation. Answers are logged; they move no check-in and pay no XP.
 */

type Part = "hear" | "write" | "say" | "talk";
type From = "copy" | "meaning" | "hearing" | "forms";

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
  onOpenSentence,
  onOpenAnswers,
}: {
  wordId: WordId;
  onBack: () => void;
  onOpenLesson: (id: LessonId) => void;
  /** A course sentence's own page (lessons/sentence.json). */
  onOpenSentence: (id: SentenceId) => void;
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

  const verb = word?.pos === "v";
  /** A verb's forms: null until the tutor has written them. */
  const [forms, setForms] = useState<WordFormTable[] | null>(null);
  // Loaded again whenever the tutor finishes a reply: it may have written them.
  useEffect(() => {
    if (!verb) return;
    api
      .wordForms(wordId)
      .then(setForms)
      .catch((cause) => setError(errorMessage(cause)));
  }, [wordId, verb, talk.job.finished]);
  /** Something to send in the word's conversation once it is open. */
  const [ask, setAsk] = useState<string | null>(null);
  useEffect(() => {
    if (ask === null || !talk.ready || talk.job.working) return;
    setAsk(null);
    void talk.send(ask);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ask, talk.ready, talk.job.working]);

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
          Practise this word as often as you like: write it, send, and write it again. The first time you write it
          from memory on a visit shows in Progress; copies and the goes after it are only checked, since the answer
          was just in view. Nothing here moves its check-ins or pays XP. A verb's forms are written by the tutor
          when you ask. The conversation is the word's own, the same one you reach from a drill, and it is kept in
          the Tutor tab under Words.
        </p>
      }
      footer={part === "talk" ? <WordTalkComposer talk={talk} /> : undefined}
    >
      <div className="word-parts">
        <Segmented value={part} options={PARTS} onChange={setPart} />
      </div>
      {part === "hear" ? (
        <Hear detail={detail} onOpenLesson={onOpenLesson} onOpenSentence={onOpenSentence} onOpenAnswers={onOpenAnswers} />
      ) : null}
      {part === "write" ? (
        <Write
          pl={word.pl}
          en={word.en}
          answer={(mode, given, at) => api.wordPracticeAnswer({ wordId, mode, given, run: run.current, ...at })}
          forms={verb ? forms : undefined}
          onAskForms={() => {
            setAsk(formsAsk(word.pl, wordId));
            setPart("talk");
          }}
          onHiding={setHiding}
        />
      ) : null}
      {part === "say" ? (
        <Say
          pl={word.pl}
          en={word.en}
          onSaid={(heard) => api.wordPracticeAnswer({ wordId, mode: "say", given: heard, run: run.current })}
        />
      ) : null}
      {part === "talk" ? <WordTalkMessages talk={talk} /> : null}
    </Screen>
  );
}

// Spec: WPR-2
function Hear({
  detail,
  onOpenLesson,
  onOpenSentence,
  onOpenAnswers,
}: {
  detail: MetWordDetail;
  onOpenLesson: (id: LessonId) => void;
  onOpenSentence: (id: SentenceId) => void;
  onOpenAnswers: () => void;
}) {
  const word = detail.word;
  return (
    <>
      <Card>
        <Stack gap={3} align="center">
          {/* Spec: WPR-11 */}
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
            {detail.examples.map(({ pl, en, sentenceId }) => (
              // Spec: SPR-1
              <ListItem
                key={pl}
                selectable={!sentenceId}
                title={<Text tone="polish">{pl}</Text>}
                subtitle={en}
                label={sentenceId ? `${pl}: practise it` : undefined}
                onClick={sentenceId ? () => onOpenSentence(sentenceId) : undefined}
                trailing={<SpeakButton text={pl} />}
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

/** Says the word as a go starts, with buttons to hear it again. */
export function HearPrompt({ pl, round }: { pl: string; round: number }) {
  useSayOnce(pl, "", `${pl}-${round}`);
  return <ListenButtons text={pl} />;
}

/** A table's name as shown: "present" → "Present". */
function tableName(name: string): string {
  return name.charAt(0).toUpperCase() + name.slice(1);
}

/** The ask that has the tutor write a verb's forms, in the word's conversation. */
export function formsAsk(pl: string, wordId: WordId): string {
  return `Write the forms of “${pl}” (${wordId}) with set_word_forms, so I can practise writing them on its page. Change nothing else.`;
}

/** How a go was written, as the answer commands take it. */
export type WriteMode = "copy" | "type" | "dictation" | "form-copy" | "form";

/**
 * Writing a word or a sentence, go after go (a sentence's page uses it too):
 * copied, from its meaning, from hearing it, or, for a verb, its forms.
 */
// Spec: WPR-3, WPR-7, WPR-8, SPR-3, SPR-7
export function Write({
  pl,
  en,
  answer,
  sentence = false,
  forms,
  onAskForms,
  onHiding,
}: {
  pl: string;
  en: string;
  /** Checks one go (and logs it, as its page does). */
  answer: (mode: WriteMode, given: string, at?: { table: number; row: number }) => Promise<WordAnswered>;
  /** A sentence: shown smaller, and checked word by word. */
  sentence?: boolean;
  /** A verb's forms: null until made; undefined for a word that is not a verb. */
  forms?: WordFormTable[] | null;
  onAskForms?: () => void;
  onHiding: (hiding: boolean) => void;
}) {
  // Copying first: a word is often still being learnt to spell.
  const [from, setFrom] = useState<From>("copy");
  const [typed, setTyped] = useState("");
  /** The last go, shown above the box while the next is written. */
  const [last, setLast] = useState<{ result: WordAnswered; person: string | null } | null>(null);
  /** This round's goes, right or not. */
  const [goes, setGoes] = useState<boolean[]>([]);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Bumped for each go from hearing it, which says the word again. */
  const [round, setRound] = useState(0);
  const [table, setTable] = useState(0);
  const [row, setRow] = useState(0);
  const [showForms, setShowForms] = useState(true);
  const input = useRef<HTMLInputElement>(null);

  const memory = from === "meaning" || from === "hearing" || (from === "forms" && !showForms);
  // The last go's check shows the answer until the next one is begun.
  const revealing = last !== null && typed === "";
  useEffect(() => {
    onHiding((from === "meaning" || from === "hearing") && !revealing);
    return () => onHiding(false);
  }, [from, revealing, onHiding]);

  const rows = forms?.[table]?.forms ?? [];
  const asked = from === "forms" ? rows[row] : undefined;

  function restart(next: From, nextTable = table) {
    setFrom(next);
    setTable(nextTable);
    setTyped("");
    setLast(null);
    setGoes([]);
    setRow(0);
    setRound((r) => r + 1);
    window.setTimeout(() => input.current?.focus(), 0);
  }

  async function check() {
    const given = typed.trim();
    if (checking || given === "" || (from === "forms" && !asked)) return;
    setChecking(true);
    setError(null);
    try {
      const mode =
        from === "copy" ? "copy" : from === "meaning" ? "type" : from === "hearing" ? "dictation" : showForms ? "form-copy" : "form";
      const result = await answer(mode, given, from === "forms" ? { table, row } : undefined);
      // Straight on to the next go: the box empties and keeps the keyboard.
      // Spec: WPR-7
      setLast({ result, person: asked ? asked.person : null });
      setGoes((all) => [...all, result.correct]);
      setTyped("");
      if (from === "forms") setRow((r) => (r + 1) % Math.max(rows.length, 1));
      if (from === "hearing") setRound((r) => r + 1);
      if (result.correct) {
        playCorrect();
        hapticRight();
      } else if (result.almost) {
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
      input.current?.focus();
    }
  }

  const right = goes.filter(Boolean).length;
  const needForms = from === "forms" && !forms;
  return (
    <div className="word-write">
      <div className="word-write__modes">
        <ChoiceRow>
          <Choice selected={from === "copy"} onClick={() => restart("copy")}>
            Copy it
          </Choice>
          <Choice selected={from === "meaning"} onClick={() => restart("meaning")}>
            From its meaning
          </Choice>
          <Choice selected={from === "hearing"} onClick={() => restart("hearing")}>
            From hearing it
          </Choice>
          {forms !== undefined && onAskForms ? (
            <Choice selected={from === "forms"} onClick={() => restart("forms")}>
              Its forms
            </Choice>
          ) : null}
        </ChoiceRow>
      </div>
      <div className="prompt-card word-write__prompt">
        {from === "copy" ? (
          <>
            <Inline gap={2} justify="center">
              <Text variant={sentence ? "headline" : "display"} tone="polish" align="center" selectable>
                {pl}
              </Text>
              <SpeakButton text={pl} size="sm" />
            </Inline>
            <Text variant="caption" tone="faint">
              {en}
            </Text>
          </>
        ) : from === "meaning" ? (
          <Text variant="headline" align="center">
            {en}
          </Text>
        ) : from === "hearing" ? (
          <HearPrompt pl={pl} round={round} />
        ) : needForms ? (
          // Spec: WPR-9
          <Stack gap={3} align="center">
            <Text tone="dim" align="center">
              Its forms aren't written yet. The tutor can write them, by person, in this word's conversation.
            </Text>
            <Button variant="primary" onClick={() => onAskForms?.()}>
              Ask the tutor for its forms
            </Button>
          </Stack>
        ) : (
          <FormsTable
            tables={forms ?? []}
            table={table}
            row={row}
            show={showForms}
            onTable={(t) => restart("forms", t)}
          />
        )}
      </div>
      {needForms ? null : (
        <>
          {from === "forms" ? (
            <div className="word-write__show">
              <Text variant="small" tone="dim">
                Show the forms
              </Text>
              <Switch label="Show the forms" checked={showForms} onChange={(on) => setShowForms(on)} />
            </div>
          ) : null}
          {last ? (
            <div
              key={goes.length}
              className="word-write__last"
              data-correct={last.result.correct}
              data-almost={last.result.almost || undefined}
            >
              {memory && !revealing ? (
                <Text variant="small" weight="bold">
                  {last.result.correct ? "Right ✓" : last.result.almost ? "Almost" : "Not quite"}
                </Text>
              ) : (
                <Inline gap={2} wrap>
                  {last.person ? (
                    <Text variant="small" tone="dim">
                      {last.person}
                    </Text>
                  ) : null}
                  <DictationDiff words={last.result.words} label={`${last.result.expected}, as written`} />
                </Inline>
              )}
              <Text variant="caption" tone="faint">
                {right} of {goes.length} right
              </Text>
            </div>
          ) : null}
          {error ? <Banner tone="error">{error}</Banner> : null}
          <input
            ref={input}
            className="word-write__input"
            aria-label="Your answer"
            value={typed}
            placeholder={asked ? `${asked.person} — ${asked.en}` : "Type it, then send"}
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            enterKeyHint="send"
            onChange={(event) => setTyped(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== "Enter") return;
              event.preventDefault();
              void check();
            }}
          />
          <Text variant="caption" tone="faint">
            {sentence
              ? "Checked word by word. Polish letters left off are marked, but still count."
              : from === "copy" || (from === "forms" && showForms)
                ? "Copy it letter for letter, Polish letters too: a missing one is marked."
                : 'Polish letters are optional — "czesc" counts as "cześć".'}
          </Text>
          <Button variant="primary" size="lg" wide disabled={checking || typed.trim() === ""} onClick={() => void check()}>
            Check
          </Button>
        </>
      )}
    </div>
  );
}

/** A verb's forms, one table at a time: the one being asked is marked, and each form shows when `show`. */
function FormsTable({
  tables,
  table,
  row,
  show,
  onTable,
}: {
  tables: WordFormTable[];
  table: number;
  row: number;
  show: boolean;
  onTable: (table: number) => void;
}) {
  return (
    <Stack gap={3}>
      {tables.length > 1 ? (
        <div className="word-forms__tables">
          <ChoiceRow>
          {tables.map((t, i) => (
            <Choice key={t.name} selected={i === table} onClick={() => onTable(i)}>
                {tableName(t.name)}
              </Choice>
            ))}
          </ChoiceRow>
        </div>
      ) : null}
      <div className="word-forms">
        {(tables[table]?.forms ?? []).map((form, i) => (
          <div key={`${form.person}-${i}`} className="word-forms__row" data-current={i === row || undefined}>
            <Text variant="small" tone="dim">
              {form.person}
            </Text>
            <Text weight="bold" tone="polish" selectable={show}>
              {show ? form.form : "· · ·"}
            </Text>
            <Text variant="caption" tone="faint">
              {form.en}
            </Text>
          </div>
        ))}
      </div>
    </Stack>
  );
}

/** Saying a word or a sentence aloud; each go is handed to `onSaid` to be checked and logged. */
// Spec: WPR-4, SPR-4
export function Say({
  pl,
  en,
  sentence = false,
  onSaid,
}: {
  pl: string;
  en: string;
  sentence?: boolean;
  onSaid: (heard: string) => Promise<unknown>;
}) {
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <div className="prompt-card">
        <Text variant={sentence ? "headline" : "display"} tone="polish" align="center" selectable>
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
          onSaid(attempt.heard).catch((cause: unknown) => setError(errorMessage(cause)));
        }}
      />
    </>
  );
}
