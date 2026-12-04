import { useEffect, useRef, useState } from "react";

import { SpeakButton } from "../components/ui";
import {
  Avatar,
  Badge,
  Banner,
  Button,
  Card,
  Confetti,
  Field,
  Inline,
  List,
  ListItem,
  Loading,
  Progress as Meter,
  Screen,
  Section,
  Stack,
  Text,
} from "../design";
import { api, errorMessage } from "../lib/api";
import {
  BRACKETS,
  CONFIRM_ITEMS,
  PASS_SHARE,
  STEP_ITEMS,
  bracketValue,
  highestPassed,
  levelName,
  nextLevel,
  startLevel,
  stepSize,
  typedRight,
  type StepResult,
} from "../lib/placement";
import { canSpeak, speakQuietly } from "../lib/speech";
import type {
  Placement,
  PlacementAnswer,
  PlacementCompetence,
  PlacementId,
  PlacementProvisional,
  PlacementStatus,
} from "../lib/schemas";

/** The interview's parts, in the order asked; each places one competence. */
type Part = "checklist" | "vocabulary-control" | "grammatical-accuracy" | "dictation" | "sounds";
const COMPETENCE: Record<Part, string> = {
  checklist: "vocabulary-range",
  "vocabulary-control": "vocabulary-control",
  "grammatical-accuracy": "grammatical-accuracy",
  dictation: "orthographic-control",
  sounds: "phonological-control",
};
const PART_TITLE: Record<Part, string> = {
  checklist: "Do you know this word?",
  "vocabulary-control": "Which word means this?",
  "grammatical-accuracy": "Which fits the gap?",
  dictation: "Write the word you hear",
  sounds: "Which did you hear?",
};

/** One question of the interview, whatever its kind. */
interface Question {
  kind: PlacementAnswer["kind"];
  competence: string;
  prompt: string;
  options: string[];
  expected: string;
  difficulty: number;
  pseudo: boolean;
  /** What is said aloud (dictation, sound pairs). */
  say?: string;
  /** What to listen for (sound pairs). */
  label?: string;
}

/** A batch being asked: a part at a level. */
interface Batch {
  part: Part;
  level: number;
  questions: Question[];
}

type Kind = "first" | "due" | "asked";

function kindOf(status: PlacementStatus): Kind {
  return status.first ? "first" : status.due ? "due" : "asked";
}

/** A day number as a date. */
function dateOf(at: number): string {
  return new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

// ------------------------------------------------------------ the report

/** A competence's bracket on the scale, with the last report's marked. */
function Scale({ bracket, previous }: { bracket: string; previous: string | null }) {
  const value = bracketValue(bracket);
  return (
    <span className="placement-scale" aria-hidden="true">
      {BRACKETS.map(([name, v]) => (
        <i key={name} data-on={v <= value || undefined} data-was={name === previous || undefined} />
      ))}
    </span>
  );
}

function movement(c: PlacementCompetence): string | null {
  if (!c.previous) return null;
  const now = bracketValue(c.bracket);
  const was = bracketValue(c.previous);
  if (now > was) return `Up from ${c.previous}`;
  if (now < was) return `Down from ${c.previous}`;
  return "Same as last time";
}

/** What a competence's bracket rests on. */
function evidence(c: PlacementCompetence): string {
  const parts: string[] = [];
  if (c.practiceAnswers > 0) parts.push(`${c.practiceRight} of ${c.practiceAnswers} right in practice`);
  if (c.interviewAnswers > 0) parts.push(`${c.interviewRight} of ${c.interviewAnswers} in the interview`);
  if (c.quote) parts.push("your writing");
  return parts.length ? parts.join(" · ") : "Nothing to go on yet: kept from before";
}

/** A placement's report: each competence's bracket, how it moved and why. */
// Spec: PLC-11
export function ReportView({ placement, fresh }: { placement: Placement; fresh?: boolean }) {
  const { report } = placement;
  return (
    <Stack gap={6}>
      {fresh && report.milestones.length > 0 ? <Confetti /> : null}
      {report.milestones.length > 0 ? (
        // Spec: PLC-17
        <Banner tone="ok">
          {report.milestones.length === 1
            ? `New: ${report.milestones[0].name} reached ${report.milestones[0].bracket} for the first time.`
            : `New: ${report.milestones.map((m) => `${m.name} ${m.bracket}`).join(", ")} — each for the first time.`}
        </Banner>
      ) : null}
      <Section
        title={`Where you stand · ${dateOf(placement.at)}`}
        info={
          <>
            <p>
              Each part of the language the app can see, placed on the CEFR&apos;s scale (Pre-A1 to C2, with the plus
              levels). It weighs your answers in practice since the last placement — only those given cold, a month
              or more after the last time — and the interview&apos;s, the harder the item the more a right answer
              counts.
            </p>
            <p>
              A bracket follows the evidence both ways: if a part slips, it goes down. Speaking is not placed: the app
              can&apos;t judge it well enough.
            </p>
          </>
        }
      >
        <Card>
          <Stack gap={4}>
            {report.competences.map((c) => (
              <div key={c.key} className="placement-row">
                <Stack gap={1}>
                  <Text weight="bold">{c.name}</Text>
                  <Text variant="caption" tone="dim">
                    {[movement(c), evidence(c)].filter(Boolean).join(" · ")}
                  </Text>
                </Stack>
                <Badge tone={c.previous && bracketValue(c.bracket) < bracketValue(c.previous) ? "neutral" : "brand"}>
                  {report.beginner ? "Pre-A1" : c.bracket}
                </Badge>
                <Scale bracket={c.bracket} previous={c.previous} />
                {c.quote ? (
                  <Text variant="small" tone="dim" as="div" selectable>
                    {c.quote}
                  </Text>
                ) : null}
              </div>
            ))}
          </Stack>
        </Card>
      </Section>
      {report.advice ? (
        <Section title="What to work on next">
          <Card>
            <Text as="p">{report.advice}</Text>
          </Card>
        </Section>
      ) : null}
      {report.writing ? (
        <Section title="Your writing">
          <Card>
            <Stack gap={2}>
              <Text variant="small" tone="dim" as="p">
                {report.writing.task}
              </Text>
              <Text tone="polish" as="p" selectable>
                {report.writing.text}
              </Text>
            </Stack>
          </Card>
        </Section>
      ) : null}
      <Text variant="small" tone="dim" as="div" align="center">
        {report.xp > 0 ? `+${report.xp} XP` : "No XP this time: one placement a month pays."}
      </Text>
    </Stack>
  );
}

/** A report of its own, opened from Progress. */
// Spec: PLC-12
export function PlacementReportScreen({ id, onBack }: { id: PlacementId; onBack: () => void }) {
  const [placement, setPlacement] = useState<Placement | null | undefined>(undefined);
  useEffect(() => {
    api
      .placementReports()
      .then((all) => setPlacement(all.find((p) => p.id === id) ?? null))
      .catch(() => setPlacement(null));
  }, [id]);
  return (
    <Screen title="Placement" onBack={onBack} nav={false}>
      {placement === undefined ? (
        <Loading />
      ) : placement === null ? (
        <Banner tone="error">This placement could not be found.</Banner>
      ) : (
        <ReportView placement={placement} />
      )}
    </Screen>
  );
}

// --------------------------------------------------------- the interview

/** The checklist: one word at a time, yes or no. */
function ChecklistAsk({ question, onAnswer }: { question: Question; onAnswer: (given: string) => void }) {
  return (
    <Stack gap={5}>
      <div className="prompt-card">
        <Text variant="headline" tone="polish" align="center" as="div">
          {question.prompt}
        </Text>
      </div>
      <Inline gap={3} justify="center">
        <Button size="lg" onClick={() => onAnswer("no")}>
          No
        </Button>
        <Button size="lg" variant="primary" onClick={() => onAnswer("yes")}>
          Yes, I know it
        </Button>
      </Inline>
      <Text variant="caption" tone="faint" align="center" as="div">
        Say yes only if you know what it means. Some of the words are made up.
      </Text>
    </Stack>
  );
}

function ChoiceAsk({ question, onAnswer }: { question: Question; onAnswer: (given: string) => void }) {
  return (
    <Stack gap={4}>
      {question.say ? (
        <div className="prompt-card listen-card">
          <SpeakButton text={question.say} label="Play it again" variant="tinted" />
          {question.label ? (
            <Text variant="caption" tone="faint">
              Listen for {question.label}
            </Text>
          ) : null}
        </div>
      ) : (
        <div className="prompt-card">
          <Text variant="lead" as="div" selectable>
            {question.prompt}
          </Text>
        </div>
      )}
      <div className="options">
        {question.options.map((option) => (
          <button key={option} className="option" onClick={() => onAnswer(option)}>
            {option}
          </button>
        ))}
      </div>
    </Stack>
  );
}

function DictationAsk({ question, onAnswer }: { question: Question; onAnswer: (given: string) => void }) {
  const [typed, setTyped] = useState("");
  return (
    <Stack gap={4}>
      <div className="prompt-card listen-card">
        <SpeakButton text={question.say ?? ""} label="Play it again" variant="tinted" />
      </div>
      <Field label="What you heard">
        <input
          value={typed}
          placeholder="Type here"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && typed.trim()) {
              event.preventDefault();
              onAnswer(typed);
            }
          }}
        />
      </Field>
      <Inline gap={3} justify="between">
        <Button variant="plain" onClick={() => onAnswer("")}>
          I don&apos;t know
        </Button>
        <Button variant="primary" disabled={!typed.trim()} onClick={() => onAnswer(typed)}>
          Next
        </Button>
      </Inline>
    </Stack>
  );
}

/** The share right of a batch; a checklist's is its hardest words', discounted by made-up words said yes to. */
function stepOf(batch: Batch, answers: PlacementAnswer[]): StepResult {
  if (batch.part !== "checklist") {
    const right = answers.filter((a) =>
      a.kind === "dictation" ? typedRight(a.expected, a.given) : a.given === a.expected,
    ).length;
    return { level: batch.level, right, total: answers.length };
  }
  const real = answers.filter((a) => !a.pseudo);
  const made = answers.filter((a) => a.pseudo);
  const top = Math.max(...real.map((a) => a.difficulty));
  const hardest = real.filter((a) => a.difficulty > top - 1);
  const discount = made.length ? Math.max(0, 1 - (2 * made.filter((a) => a.given === "yes").length) / made.length) : 1;
  const yes = hardest.filter((a) => a.given === "yes").length * discount;
  return { level: batch.level, right: Math.round(yes), total: hardest.length };
}

/**
 * Taking a placement: what the learner wants the language for (the first
 * time), the interview's parts, a short piece of writing, then the report.
 */
// Spec: PLC-7, PLC-8, PLC-9, PLC-10, PLC-18
export function PlacementScreen({
  onBack,
  onDone,
  onAskTutor,
}: {
  onBack: () => void;
  /** A report was written: XP and the Exercises tab change. */
  onDone: () => void;
  onAskTutor: (ask: string) => void;
}) {
  const [status, setStatus] = useState<PlacementStatus | null>(null);
  const [provisional, setProvisional] = useState<PlacementProvisional[] | null>(null);
  const [stage, setStage] = useState<"intro" | "asking" | "writing" | "finishing" | "report">("intro");
  const [goal, setGoal] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [batch, setBatch] = useState<Batch | null>(null);
  const [index, setIndex] = useState(0);
  const [task, setTask] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [placement, setPlacement] = useState<Placement | null>(null);
  const answers = useRef<PlacementAnswer[]>([]);
  const batchAnswers = useRef<PlacementAnswer[]>([]);
  const histories = useRef<Partial<Record<Part, StepResult[]>>>({});
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    api.placementStatus().then(setStatus, (cause) => setError(errorMessage(cause)));
    api.placementBegin().then(setProvisional, (cause) => setError(errorMessage(cause)));
  }, []);

  const parts: Part[] = canSpeak()
    ? ["checklist", "vocabulary-control", "grammatical-accuracy", "dictation", "sounds"]
    : ["checklist", "vocabulary-control", "grammatical-accuracy"];
  const where = (part: Part) => provisional?.find((p) => p.key === COMPETENCE[part]);
  const maxItems = status?.maxItems ?? 80;

  /** Questions of a part at a level, n of them. */
  async function load(part: Part, level: number, n: number): Promise<Question[]> {
    const competence = COMPETENCE[part];
    const settled = where(part)?.settled ?? false;
    switch (part) {
      case "checklist":
        return (await api.placementChecklist(level, settled)).map((w) => ({
          kind: "checklist",
          competence,
          prompt: w.word,
          options: ["yes", "no"],
          expected: w.pseudo ? "no" : "yes",
          difficulty: w.difficulty,
          pseudo: w.pseudo,
        }));
      case "dictation":
        return (await api.placementDictation(level, n)).map((w) => ({
          kind: "dictation",
          competence,
          prompt: "",
          options: [],
          expected: w.word,
          difficulty: w.difficulty,
          pseudo: false,
          say: w.word,
        }));
      case "sounds":
        return (await api.placementSounds(n)).map((s) => ({
          kind: "sounds",
          competence,
          prompt: `Which did you hear? (${s.label})`,
          options: s.options,
          expected: s.answer,
          difficulty: s.difficulty,
          pseudo: false,
          say: s.answer,
          label: s.label,
        }));
      default:
        return (await api.placementItems(competence, levelName(level), n)).map((item) => ({
          kind: "choice",
          competence,
          prompt: item.prompt,
          options: item.options,
          expected: item.answer,
          difficulty: item.difficulty,
          pseudo: false,
        }));
    }
  }

  /** Asks the next step: of the same part while its steps go on, else the next part's first; then the writing. */
  async function ask(from: number, history: StepResult[]) {
    let partIndex = from;
    let steps = history;
    while (partIndex < parts.length) {
      const part = parts[partIndex];
      const p = where(part);
      const settled = p?.settled ?? false;
      // The checklist spans three levels a time: it starts a level in, and steps three up.
      const start = part === "checklist" ? Math.min(5, Math.max(2, startLevel(p?.theta ?? 1))) : startLevel(p?.theta ?? 1);
      let level: number | null;
      if (part === "checklist") {
        const last = steps[steps.length - 1];
        level =
          steps.length === 0
            ? start
            : !settled && steps.length === 1 && last.total > 0 && last.right / last.total >= PASS_SHARE && last.level < 5
              ? Math.min(5, last.level + 3)
              : null;
      } else if (part === "sounds") {
        level = steps.length === 0 ? 1 : null;
      } else {
        level = nextLevel(steps, start, settled);
      }
      const wanted = part === "checklist" ? (settled ? 11 : 22) : settled ? CONFIRM_ITEMS : STEP_ITEMS;
      const left = maxItems - answers.current.length;
      const n = level === null ? 0 : stepSize(wanted, left, parts.length - partIndex - 1);
      if (level !== null && n > 0) {
        setLoading(true);
        setError(null);
        try {
          const questions = (await load(part, level, n)).slice(0, part === "checklist" ? left : n);
          if (questions.length > 0) {
            histories.current[part] = steps;
            batchAnswers.current = [];
            setBatch({ part, level, questions });
            setIndex(0);
            setStage("asking");
            return;
          }
        } catch (cause) {
          setError(errorMessage(cause));
          histories.current[part] = steps;
          setBatch({ part, level, questions: [] });
          setStage("asking");
          return;
        } finally {
          setLoading(false);
        }
      }
      partIndex += 1;
      steps = histories.current[parts[partIndex]] ?? [];
    }
    void startWriting();
  }

  async function startWriting() {
    setStage("writing");
    setLoading(true);
    const passed = [highestPassed(histories.current["vocabulary-control"] ?? []), highestPassed(histories.current["grammatical-accuracy"] ?? [])]
      .filter((v): v is number => v !== null);
    const written = (provisional ?? []).filter((p) =>
      ["sociolinguistic-appropriateness", "coherence-cohesion", "propositional-precision"].includes(p.key),
    );
    const level = passed.length
      ? Math.max(...passed)
      : startLevel(written.reduce((sum, p) => sum + p.theta, 0) / Math.max(1, written.length));
    try {
      setTask(await api.placementWritingTask(levelName(level)));
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }

  function answer(given: string) {
    if (!batch) return;
    const q = batch.questions[index];
    const a: PlacementAnswer = {
      competence: q.competence,
      kind: q.kind,
      difficulty: q.difficulty,
      prompt: q.prompt || q.say || "",
      expected: q.expected,
      given,
      options: q.options,
      pseudo: q.pseudo,
    };
    answers.current.push(a);
    batchAnswers.current.push(a);
    if (index + 1 < batch.questions.length) {
      setIndex(index + 1);
      return;
    }
    const steps = [...(histories.current[batch.part] ?? []), stepOf(batch, batchAnswers.current)];
    histories.current[batch.part] = steps;
    setBatch(null);
    void ask(parts.indexOf(batch.part), steps);
  }

  function skipPart() {
    if (!batch) return;
    const next = parts.indexOf(batch.part) + 1;
    setBatch(null);
    setError(null);
    void ask(next, histories.current[parts[next]] ?? []);
  }

  async function finish(beginner: boolean) {
    if (!status) return;
    setStage("finishing");
    setError(null);
    try {
      const written = await api.placementFinish({
        kind: kindOf(status),
        beginner,
        answers: beginner ? [] : answers.current,
        writing: !beginner && task && text.trim() ? { task, text } : null,
        goal: goal.trim(),
      });
      setPlacement(written);
      setStage("report");
      onDone();
    } catch (cause) {
      setError(errorMessage(cause));
      setStage(beginner ? "intro" : "writing");
    }
  }

  // Say the word as its question comes up.
  const current = batch?.questions[index];
  useEffect(() => {
    if (!current?.say) return undefined;
    const timer = window.setTimeout(() => speakQuietly(current.say ?? ""), 250);
    return () => window.clearTimeout(timer);
  }, [current]);

  const first = status?.first ?? false;
  const asked = answers.current.length;

  if (stage === "report" && placement) {
    return (
      <Screen title="Your placement" onBack={onBack} nav={false}>
        <ReportView placement={placement} fresh />
        {first ? (
          // Spec: PLC-18
          <Button
            variant="primary"
            size="lg"
            wide
            onClick={() =>
              onAskTutor(
                `Make my first course, from my placement just now${goal.trim() ? ` and what I want Polish for: ${goal.trim()}` : ""}.`,
              )
            }
          >
            Make my first course
          </Button>
        ) : (
          <Button variant="primary" size="lg" wide onClick={onBack}>
            Done
          </Button>
        )}
      </Screen>
    );
  }

  return (
    <Screen
      title={first ? "Find your level" : "Placement"}
      subtitle={stage === "asking" || stage === "writing" ? `${asked} of at most ${maxItems} answered` : undefined}
      onBack={onBack}
      nav={false}
    >
      {error ? <Banner tone="error">{error}</Banner> : null}
      {status && !status.ready ? (
        <Banner tone="info">A placement needs a chat model: add your key and pick a model in Settings → AI.</Banner>
      ) : null}

      {stage === "intro" ? (
        <Stack gap={5}>
          <Card>
            <Stack gap={3}>
              <Text as="p">
                {first
                  ? "A short interview — about a quarter of an hour — finds where you stand in each part of Polish. The tutor then makes your first course from it."
                  : "See where you stand now. The interview asks most about what your practice since last time leaves unclear."}
              </Text>
              {provisional && !first ? (
                <Text variant="small" tone="dim" as="p">
                  {`${provisional.filter((p) => p.settled).length} of ${provisional.length} parts are already clear from your practice: those only get a few questions.`}
                </Text>
              ) : null}
            </Stack>
          </Card>
          {first ? (
            <Field label="What do you want Polish for?" hint="Family, a move, work, travel — the tutor builds on it.">
              <textarea rows={3} value={goal} onChange={(event) => setGoal(event.target.value)} />
            </Field>
          ) : null}
          <Button
            variant="primary"
            size="lg"
            wide
            loading={loading}
            disabled={!status?.ready || !provisional}
            onClick={() => void ask(0, [])}
          >
            Start
          </Button>
          {first ? (
            <Button wide disabled={!status} onClick={() => void finish(true)}>
              I&apos;m a complete beginner
            </Button>
          ) : null}
        </Stack>
      ) : null}

      {stage === "asking" ? (
        <Stack gap={5}>
          <Meter value={asked} max={maxItems} size="sm" />
          {loading || !batch ? (
            <Loading label="Making the next questions…" />
          ) : batch.questions.length === 0 ? (
            <Stack gap={3}>
              <Button variant="primary" wide onClick={() => void ask(parts.indexOf(batch.part), histories.current[batch.part] ?? [])}>
                Try again
              </Button>
              <Button wide onClick={skipPart}>
                Skip this part
              </Button>
            </Stack>
          ) : current ? (
            <div key={`${batch.part}:${batch.level}:${index}`} className="exercise-in">
              <Stack gap={4}>
                <Inline justify="between">
                  <Text variant="eyebrow">{PART_TITLE[batch.part]}</Text>
                  <Text variant="caption" tone="faint">
                    {batch.part === "checklist" ? "" : levelName(batch.level)}
                  </Text>
                </Inline>
                {current.kind === "checklist" ? (
                  <ChecklistAsk question={current} onAnswer={answer} />
                ) : current.kind === "dictation" ? (
                  <DictationAsk key={index} question={current} onAnswer={answer} />
                ) : (
                  <ChoiceAsk question={current} onAnswer={answer} />
                )}
              </Stack>
            </div>
          ) : null}
        </Stack>
      ) : null}

      {stage === "writing" || stage === "finishing" ? (
        <Stack gap={4}>
          <Text variant="eyebrow">Last: a few lines of writing</Text>
          {task === null ? (
            loading ? (
              <Loading label="Setting the task…" />
            ) : (
              <Button wide onClick={() => void startWriting()}>
                Try again
              </Button>
            )
          ) : (
            <>
              <Card>
                <Text as="p">{task}</Text>
              </Card>
              <Field label="In Polish" hint="Write what you can; it is rated on what you get across and how it fits.">
                <textarea rows={6} value={text} onChange={(event) => setText(event.target.value)} />
              </Field>
            </>
          )}
          <Button
            variant="primary"
            size="lg"
            wide
            loading={stage === "finishing"}
            disabled={task !== null && !text.trim()}
            onClick={() => void finish(false)}
          >
            {task === null ? "Finish without writing" : "Hand it in"}
          </Button>
          {task !== null ? (
            <Button variant="plain" wide disabled={stage === "finishing"} onClick={() => void finish(false)}>
              Skip the writing
            </Button>
          ) : null}
        </Stack>
      ) : null}
    </Screen>
  );
}

// --------------------------------------------------- where it is shown

/** Days until the next placement is due, as the card says it. */
function dueLine(status: PlacementStatus, today: number): string {
  if (status.first) return "Not taken yet";
  if (status.due) return "Due now";
  const days = (status.dueDay ?? today) - today;
  return `Next in ${days} day${days === 1 ? "" : "s"}`;
}

/** Whether a placement is due, kept fresh as XP changes. */
export function usePlacementStatus(refreshKey: unknown): PlacementStatus | null {
  const [status, setStatus] = useState<PlacementStatus | null>(null);
  useEffect(() => {
    api.placementStatus().then(setStatus, () => setStatus(null));
  }, [refreshKey]);
  return status;
}

/**
 * The Exercises tab's entry: the first placement as the thing to do, or a
 * row when the next is due.
 */
// Spec: PLC-15, PLC-18
export function PlacementEntry({ status, onOpen }: { status: PlacementStatus | null; onOpen: () => void }) {
  if (!status?.ready) return null;
  if (status.first) {
    return (
      <Card>
        <Stack gap={3}>
          <Text variant="title" as="h2">
            Find your level
          </Text>
          <Text variant="small" tone="dim" as="p">
            A short interview on what you know, then the tutor makes your first course from it — and any course you
            ask for after.
          </Text>
          <Button variant="primary" onClick={onOpen}>
            Start
          </Button>
        </Stack>
      </Card>
    );
  }
  if (!status.due) return null;
  return (
    <ListItem
      leading={<Avatar>🧭</Avatar>}
      title="Monthly placement"
      subtitle="Due: see where you stand now"
      trailing={<Badge tone="gold">Due</Badge>}
      chevron
      onClick={onOpen}
    />
  );
}

/** The Progress page's card: the latest brackets, their history, and taking one. */
// Spec: PLC-12, PLC-15
export function LevelCard({
  today,
  refreshKey,
  onTake,
  onOpenReport,
}: {
  today: number;
  refreshKey: unknown;
  onTake: () => void;
  onOpenReport: (id: PlacementId) => void;
}) {
  const status = usePlacementStatus(refreshKey);
  const [reports, setReports] = useState<Placement[]>([]);
  useEffect(() => {
    api.placementReports().then(setReports, () => setReports([]));
  }, [refreshKey]);
  if (!status) return null;
  const latest = status.latest;
  // Oldest first, the last six.
  const history = [...reports].reverse().slice(-6);
  return (
    <Section
      title={`Your level · ${dueLine(status, today)}`}
      info={
        <p>
          A placement puts you in a CEFR bracket in each part of the language the app can see, from your practice and
          a short interview. One is due a month after the last and pays XP; you can take one any time. Brackets follow
          the evidence, down as well as up.
        </p>
      }
    >
      <Card>
        <Stack gap={4}>
          {latest ? (
            latest.report.competences.map((c) => (
              <div key={c.key} className="placement-row">
                <Text variant="small">{c.name}</Text>
                <Badge tone="brand">{c.bracket}</Badge>
                <Scale bracket={c.bracket} previous={c.previous} />
              </div>
            ))
          ) : (
            <Text variant="small" tone="dim" as="p">
              Find where you stand in each part of Polish: vocabulary, grammar, spelling, telling sounds apart and
              writing.
            </Text>
          )}
          {history.length > 1 ? (
            <Stack gap={2}>
              <Text variant="caption" tone="dim">
                Over time
              </Text>
              {history[0].report.competences.map((c) => (
                <Inline key={c.key} justify="between" wrap>
                  <Text variant="caption">{c.name}</Text>
                  <Text variant="caption" tone="dim">
                    {history
                      .map((p) => p.report.competences.find((x) => x.key === c.key)?.bracket ?? "–")
                      .join(" → ")}
                  </Text>
                </Inline>
              ))}
            </Stack>
          ) : null}
          <Button variant={status.due || status.first ? "primary" : "secondary"} disabled={!status.ready} onClick={onTake}>
            {status.first ? "Take your first placement" : "Take a placement"}
          </Button>
        </Stack>
      </Card>
      {reports.length > 0 ? (
        <List>
          {reports.map((p) => (
            <ListItem
              key={p.id}
              title={dateOf(p.at)}
              subtitle={
                p.report.milestones.length
                  ? `${p.report.milestones.length} bracket${p.report.milestones.length === 1 ? "" : "s"} reached for the first time`
                  : p.report.kind === "first"
                    ? "Your first"
                    : undefined
              }
              onClick={() => onOpenReport(p.id)}
            />
          ))}
        </List>
      ) : null}
    </Section>
  );
}
