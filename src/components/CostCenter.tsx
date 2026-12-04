import { useEffect, useState } from "react";

import {
  Badge,
  Banner,
  List,
  ListEmpty,
  ListItem,
  Progress,
  Section,
  Segmented,
  Spinner,
  Stack,
  Stat,
  StatGrid,
} from "../design";
import { api, errorMessage } from "../lib/api";
import { dayToDate } from "../lib/lessons";
import type { CostSummary, FeatureCost } from "../lib/schemas";

const FEATURES: Record<string, string> = {
  tutor: "Tutor",
  examiner: "Conversations",
  "writing partner": "Writing partner",
  pictures: "Pictures",
  "scene spots": "Finding things in scenes",
  hearing: "Hearing you speak",
  "fact check": "Fact checks",
  songwriter: "Song lyrics",
  songs: "Song audio",
  "word chat": "Talk about it",
  // Before word chats were saved tutor conversations.
  explain: "Talk about it (earlier)",
  speech: "Speech",
  "key test": "Key test",
  radio: "Radio",
  placement: "Placement",
};

/** The windows to look over; "24h" is the last 24 hours, hour by hour. */
const WINDOWS: { value: string; label: string }[] = [
  { value: "24h", label: "24 hours" },
  { value: "7", label: "7 days" },
  { value: "30", label: "30 days" },
  { value: "90", label: "90 days" },
];

function featureName(feature: string): string {
  return FEATURES[feature] ?? feature.charAt(0).toUpperCase() + feature.slice(1);
}

/** Dollars, with enough precision that a cent-sized day is not "$0.00". */
function usd(amount: number): string {
  if (amount === 0) return "$0";
  if (amount < 0.001) return "<$0.001";
  if (amount < 1) return `$${amount.toFixed(3)}`;
  return `$${amount.toFixed(2)}`;
}

/** When an hour starts and ends, on the device's clock: "14:00–15:00". */
function hourSpan(start: number): string {
  const at = (seconds: number) =>
    new Date(seconds * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  return `${at(start)}–${at(start + 3600)}`;
}

function unpriced(cost: FeatureCost): boolean {
  return cost.calls > 0 && cost.calls === cost.unpriced;
}

function uses(cost: FeatureCost): string {
  const noun = cost.feature === "speech" ? "clip" : cost.feature === "songs" ? "song" : "request";
  const count = `${cost.calls} ${noun}${cost.calls === 1 ? "" : "s"}`;
  if (cost.unpriced === 0) return count;
  return unpriced(cost) ? `${count} · price not reported` : `${count} · ${cost.unpriced} unpriced`;
}

/**
 * What the AI features cost: today, over a window, per feature, and day by
 * day — or, over the last 24 hours, hour by hour — with each one's features.
 * Prices are what the providers report.
 */
// Spec: AI-11
export function CostCenter() {
  const [range, setRange] = useState("30");
  const [summary, setSummary] = useState<CostSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      // The last 24 hours come with any window.
      .costsSummary(range === "24h" ? 1 : Number(range))
      .then((next) => {
        if (live) setSummary(next);
      })
      .catch((cause) => {
        if (live) setError(errorMessage(cause));
      });
    return () => {
      live = false;
    };
  }, [range]);

  const hourly = range === "24h";
  const features = summary ? (hourly ? summary.hourly.features : summary.features) : [];
  const windowLabel = hourly ? "24 hours" : `${summary?.days ?? range} days`;
  const top = Math.max(0, ...features.map((f) => f.costUsd));
  const periods = !summary
    ? []
    : hourly
      ? summary.hourly.perHour.map((hour) => ({ key: hour.start, title: hourSpan(hour.start), ...hour }))
      : summary.perDay.map((day) => ({
          key: day.day,
          title: day.day === summary.today ? "Today" : dayToDate(day.day),
          ...day,
        }));

  return (
    <>
      <Section
        title="AI costs"
        info={
          <>
            <p>
              Every request to an AI service is logged with the feature that made it. Chat requests — the tutor,
              conversations, song lyrics and explanations — are priced by OpenRouter itself.
            </p>
            <p>
              Song audio is priced from the kie.ai credits Suno used, at about $0.005 a credit. OpenRouter does not
              report a price for speech, so speech shows how many clips were made. Replaying downloaded audio is free.
            </p>
            <p>Costs are part of the database export.</p>
          </>
        }
      >
        {error ? <Banner tone="error">{error}</Banner> : null}
        {!summary ? (
          error ? null : (
            <Spinner />
          )
        ) : (
          <Stack gap={3}>
            <StatGrid>
              <Stat value={usd(summary.todayUsd)} label="today" />
              <Stat value={usd(hourly ? summary.hourly.totalUsd : summary.totalUsd)} label={windowLabel} />
              <Stat value={usd(summary.allTimeUsd)} label="all time" />
            </StatGrid>
            <Segmented value={range} options={WINDOWS} onChange={setRange} />
            <List>
              {features.length === 0 ? (
                <ListEmpty>No AI use in the last {windowLabel}.</ListEmpty>
              ) : (
                features.map((cost) => (
                  <ListItem
                    key={cost.feature}
                    title={featureName(cost.feature)}
                    subtitle={
                      <Stack gap={1}>
                        {uses(cost)}
                        {top > 0 && cost.costUsd > 0 ? <Progress value={cost.costUsd} max={top} size="sm" /> : null}
                      </Stack>
                    }
                    trailing={
                      <Badge tone={cost.costUsd > 0 ? "brand" : "neutral"}>
                        {unpriced(cost) ? "—" : usd(cost.costUsd)}
                      </Badge>
                    }
                  />
                ))
              )}
            </List>
          </Stack>
        )}
      </Section>

      {periods.length > 0 ? (
        <Section title={hourly ? "AI costs per hour" : "AI costs per day"}>
          <List>
            {periods.map((day) => (
              <ListItem
                key={day.key}
                title={day.title}
                subtitle={day.features
                  .map((cost) =>
                    unpriced(cost)
                      ? `${featureName(cost.feature)} ×${cost.calls}`
                      : `${featureName(cost.feature)} ${usd(cost.costUsd)}`,
                  )
                  .join(" · ")}
                trailing={<Badge>{usd(day.costUsd)}</Badge>}
              />
            ))}
          </List>
        </Section>
      ) : null}
    </>
  );
}
