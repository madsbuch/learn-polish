import { useEffect, useState } from "react";

import {
  Badge,
  Banner,
  Button,
  ConfirmButton,
  Field,
  List,
  ListEmpty,
  ListItem,
  Loading,
  Section,
  Sheet,
  Stack,
  Text,
} from "../design";
import { api, errorMessage } from "../lib/api";
import type { AiModel, BenchItem, BenchItemDetail, BenchRun } from "../lib/schemas";
import { onEvent } from "../lib/events";
import { BenchProgressSchema } from "../lib/schemas";
import { toast } from "../lib/toast";
import { copyText } from "./Diagnostics";

/** What each part tests, behind its ⓘ. */
const ABOUT: Record<string, string> = {
  polish:
    "Short items with one right answer: cases, verb forms, aspect, numbers, fixing a planted mistake, translating. The answer has to come in the form asked for; a right answer dug out of an explanation counts half.",
  tools:
    "The tutor's real prompt and tools, with an example learner who has a Restaurant and a Family course. Tools that only look are answered from that example, so the model may look before it acts; the first tool that would change something ends the item, and nothing is made.",
  rules:
    "What the prompts ask: answer in the learner's language, keep turns short, give Polish a player, show no ids, correct a slip, and stay in simple Polish as the writing partner.",
  writing:
    "The songwriter and the example sentences on their real prompts: is the answer readable by the app, and does it meet what was asked.",
  placement:
    "The placement's real prompts: questions made for a level (well formed, their answer among their options, the words asked for), a writing task, and the rating of three fixed pieces of writing — a beginner's, an upper-intermediate's and one off the task — each of which must land in a span of brackets.",
  radio:
    "The radio's mixing agent on its real prompt and tools, with an example library: a bridge before every item, a song first, no episode too soon, the ids it was given, and new orders only now and then.",
};

const ROLES: Record<string, string> = {
  system: "System prompt",
  user: "User",
  assistant: "Assistant",
  tools: "Tools offered",
};

function tone(score: number): "mint" | "gold" | "crimson" {
  return score >= 85 ? "mint" : score >= 65 ? "gold" : "crimson";
}

function money(cost: number | null): string {
  if (cost === null) return "price not reported";
  return cost < 0.01 ? `$${cost.toFixed(4)}` : `$${cost.toFixed(3)}`;
}

function mark(score: number): string {
  return score >= 1 ? "✓" : score > 0 ? "◐" : "✗";
}

function summary(run: BenchRun): string {
  return run.parts.map((p) => `${p.label} ${p.score}`).join(" · ");
}

/**
 * The model benchmark: run the app's own test suite on a model and compare
 * the scores, speed and price of every run.
 */
export function Benchmark({ onClose }: { onClose: () => void }) {
  const [runs, setRuns] = useState<BenchRun[] | null>(null);
  const [models, setModels] = useState<AiModel[]>([]);
  const [model, setModel] = useState("");
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<BenchRun | null>(null);

  const load = () =>
    api
      .benchRuns()
      .then(setRuns)
      .catch((cause) => setError(errorMessage(cause)));
  useEffect(() => {
    void load();
    api
      .aiListModels()
      .then((list) => setModels(list.filter((m) => m.tools && m.voices.length === 0)))
      .catch(() => {});
    const off = onEvent(BenchProgressSchema, "bench://progress", (event) =>
      setProgress(event.payload),
    );
    return () => {
      void off.then((stop) => stop());
    };
  }, []);

  async function run() {
    if (!model || running) return;
    setRunning(true);
    setError(null);
    setProgress(null);
    try {
      const result = await api.benchRun(model);
      await load();
      setOpen(result);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setRunning(false);
    }
  }

  const name = (id: string) => models.find((m) => m.id === id)?.name ?? id;

  return (
    <Sheet title="Benchmark" onClose={onClose}>
      <Stack gap={4}>
        <Text variant="small" tone="dim">
          About 65 tests of the jobs this app gives a model: correct Polish, the tutor's tools, the app's rules, the
          songwriter, the radio and placement. Scored by fixed rules, not by another model. Tap a test to see what the model was
          sent and what it answered.
        </Text>
        <Field label="Model to test">
          <select value={model} onChange={(event) => setModel(event.target.value)} disabled={running}>
            <option value="">— choose a model —</option>
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
        </Field>
        <Button variant="primary" wide loading={running} disabled={!model} onClick={() => void run()}>
          {running ? (progress ? `Testing… ${progress.done} of ${progress.total}` : "Testing…") : "Run the benchmark"}
        </Button>
        {error ? <Banner tone="error">{error}</Banner> : null}

        <Section title="Results">
          <List>
            {runs === null ? null : runs.length === 0 ? (
              <ListEmpty>No runs yet.</ListEmpty>
            ) : (
              runs.map((r) => (
                <ListItem
                  key={r.id}
                  title={name(r.model)}
                  subtitle={`${summary(r)} · ${r.seconds.toFixed(1)} s · ${money(r.costUsd)}`}
                  trailing={<Badge tone={tone(r.score)}>{r.score}</Badge>}
                  chevron
                  onClick={() => setOpen(r)}
                />
              ))
            )}
          </List>
        </Section>
      </Stack>

      {open ? (
        <RunSheet
          run={open}
          title={`${name(open.model)} · ${open.score}`}
          onClose={() => setOpen(null)}
          onDeleted={async () => {
            setOpen(null);
            await load();
          }}
        />
      ) : null}
    </Sheet>
  );
}

/** One run: its parts, each with its items, weakest first. */
function RunSheet({
  run,
  title,
  onClose,
  onDeleted,
}: {
  run: BenchRun;
  title: string;
  onClose: () => void;
  onDeleted: () => Promise<void>;
}) {
  const [item, setItem] = useState<number | null>(null);
  const indexed = run.items.map((entry, index) => ({ entry, index }));
  return (
    <Sheet title={title} onClose={onClose}>
      <Stack gap={4}>
        <Text variant="small" tone="dim">
          {summary(run)} · {run.seconds.toFixed(1)} s per test · {money(run.costUsd)} ·{" "}
          {new Date(run.createdAt * 1000).toLocaleString()}
        </Text>
        {run.parts.map((part) => (
          <Section key={part.key} title={`${part.label} · ${part.score}`} info={<p>{ABOUT[part.key]}</p>}>
            <List>
              {indexed
                .filter(({ entry }) => entry.part === part.key)
                .sort((a, b) => a.entry.score - b.entry.score)
                .map(({ entry, index }) => (
                  <ListItem
                    key={entry.name}
                    title={`${mark(entry.score)} ${entry.name}`}
                    subtitle={entry.note || entry.answer}
                    chevron
                    onClick={() => setItem(index)}
                  />
                ))}
            </List>
          </Section>
        ))}
        <ConfirmButton
          label="Delete this run"
          confirmLabel="Delete"
          question="Delete this benchmark run?"
          wide
          onConfirm={async () => {
            await api.benchDelete(run.id);
            await onDeleted();
          }}
        />
      </Stack>
      {item !== null && run.items[item] ? (
        <ItemSheet run={run} index={item} item={run.items[item]} onClose={() => setItem(null)} />
      ) : null}
    </Sheet>
  );
}

/** One test in full: what it looks for, what went wrong, what was sent and what came back. */
// Spec: AI-14
function ItemSheet({
  run,
  index,
  item,
  onClose,
}: {
  run: BenchRun;
  index: number;
  item: BenchItem;
  onClose: () => void;
}) {
  const [detail, setDetail] = useState<BenchItemDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api
      .benchItem(run.id, index)
      .then(setDetail)
      .catch((cause) => setError(errorMessage(cause)));
  }, [run.id, index]);

  const asText = (d: BenchItemDetail) =>
    [
      `${item.name} — ${Math.round(item.score * 100)}%`,
      item.expect ? `Looks for: ${item.expect}` : "",
      item.note ? `Went wrong: ${item.note}` : "",
      ...d.prompt.map((said) => `--- ${ROLES[said.role] ?? said.role} ---\n${said.text}`),
      `--- Answered ---\n${d.reply}`,
    ]
      .filter(Boolean)
      .join("\n\n");

  return (
    <Sheet title={item.name} onClose={onClose}>
      <Stack gap={4}>
        <Stack gap={2}>
          <Text variant="lead" weight="bold">
            {mark(item.score)} {Math.round(item.score * 100)}%
          </Text>
          {item.expect ? (
            <Text variant="small">
              <Text variant="small" weight="bold">
                Looks for:{" "}
              </Text>
              {item.expect}
            </Text>
          ) : null}
          {item.note ? (
            <Text variant="small" tone="bad">
              {item.note}
            </Text>
          ) : null}
        </Stack>
        {error ? <Banner tone="error">{error}</Banner> : null}
        {detail === null && !error ? <Loading /> : null}
        {detail ? (
          <>
            <Section title="Answered">
              <pre className="bench-text selectable">{detail.reply || item.answer || "(nothing)"}</pre>
            </Section>
            <Section title="Sent">
              {detail.prompt.length === 0 ? (
                <Text variant="small" tone="dim">
                  Not kept: this run is from before the benchmark kept what it sent.
                </Text>
              ) : (
                <Stack gap={3}>
                  {detail.prompt.map((said, at) => (
                    <Stack key={at} gap={1}>
                      <Text variant="caption" tone="dim" weight="bold">
                        {ROLES[said.role] ?? said.role}
                      </Text>
                      <pre className="bench-text selectable">{said.text}</pre>
                    </Stack>
                  ))}
                </Stack>
              )}
            </Section>
            <Button
              wide
              onClick={async () => {
                try {
                  await copyText(asText(detail));
                  toast("Copied — paste it into a message.");
                } catch (cause) {
                  toast(errorMessage(cause));
                }
              }}
            >
              Copy the test
            </Button>
          </>
        ) : null}
      </Stack>
    </Sheet>
  );
}
