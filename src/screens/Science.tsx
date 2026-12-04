import type { ReactNode } from "react";

import { Card, Screen, Section, Stack, Text } from "../design";

/** The language taught, and the app's name, as the page says them. */
const LANGUAGE = "Polish";
const APP = "Polski";
/** Sounds an English ear runs together, in this language. */
const SOUNDS = "sz and ś";
/** What a learner picks when a word's form is theirs to choose. */
const FORMS = "a noun's case or a verb's person";

/** One part of the page: a heading and a few short paragraphs. */
function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Section title={title}>
      <Card>
        <Stack gap={3}>{children}</Stack>
      </Card>
    </Section>
  );
}

function P({ children }: { children: ReactNode }) {
  return (
    <Text as="p" variant="body">
      {children}
    </Text>
  );
}

/** A finding: what research found, then what the app does about it. */
function Finding({ title, cite, children }: { title: string; cite: string; children: ReactNode }) {
  return (
    <P>
      <strong>{title}</strong> {children} <Text as="span" variant="small" tone="dim">{`(${cite})`}</Text>
    </P>
  );
}

/** Every work the page cites, in the order of their authors' names. */
const REFERENCES: string[] = [
  "Bahrick, H. P. (1984). Semantic memory content in permastore: Fifty years of memory for Spanish learned in school. Journal of Experimental Psychology: General, 113(1), 1–29.",
  "Bahrick, H. P., Bahrick, L. E., Bahrick, A. S., & Bahrick, P. E. (1993). Maintenance of foreign language vocabulary and the spacing effect. Psychological Science, 4(5), 316–321.",
  "Bjork, R. A. (1994). Memory and metamemory considerations in the training of human beings. In J. Metcalfe & A. Shimamura (Eds.), Metacognition: Knowing about knowing (pp. 185–205). MIT Press.",
  "Cepeda, N. J., Pashler, H., Vul, E., Wixted, J. T., & Rohrer, D. (2006). Distributed practice in verbal recall tasks: A review and quantitative synthesis. Psychological Bulletin, 132(3), 354–380.",
  "Cepeda, N. J., Vul, E., Rohrer, D., Wixted, J. T., & Pashler, H. (2008). Spacing effects in learning: A temporal ridgeline of optimal retention. Psychological Science, 19(11), 1095–1102.",
  "Dörnyei, Z. (2001). Motivational strategies in the language classroom. Cambridge University Press.",
  "Ebbinghaus, H. (1885). Über das Gedächtnis. Duncker & Humblot.",
  "Hattie, J., & Timperley, H. (2007). The power of feedback. Review of Educational Research, 77(1), 81–112.",
  "Karpicke, J. D., & Roediger, H. L. (2008). The critical importance of retrieval for learning. Science, 319(5865), 966–968.",
  "Kornell, N., & Bjork, R. A. (2008). Learning concepts and categories: Is spacing the “enemy of induction”? Psychological Science, 19(6), 585–592.",
  "Kornell, N., Hays, M. J., & Bjork, R. A. (2009). Unsuccessful retrieval attempts enhance subsequent learning. Journal of Experimental Psychology: Learning, Memory, and Cognition, 35(4), 989–998.",
  "Krashen, S. D. (1982). Principles and practice in second language acquisition. Pergamon.",
  "Laufer, B. (1998). The development of passive and active vocabulary in a second language: Same or different? Applied Linguistics, 19(2), 255–271.",
  "Li, S. (2010). The effectiveness of corrective feedback in SLA: A meta-analysis. Language Learning, 60(2), 309–365.",
  "Logan, J. S., Lively, S. E., & Pisoni, D. B. (1991). Training Japanese listeners to identify English /r/ and /l/: A first report. Journal of the Acoustical Society of America, 89(2), 874–886.",
  "Nation, I. S. P. (2013). Learning vocabulary in another language (2nd ed.). Cambridge University Press.",
  "Paivio, A. (1986). Mental representations: A dual coding approach. Oxford University Press.",
  "Pienemann, M. (1998). Language processing and second language development: Processability theory. John Benjamins.",
  "Roediger, H. L., & Karpicke, J. D. (2006). Test-enhanced learning: Taking memory tests improves long-term retention. Psychological Science, 17(3), 249–255.",
  "Rohrer, D., & Taylor, K. (2007). The shuffling of mathematics problems improves learning. Instructional Science, 35(6), 481–498.",
  "Swain, M. (1985). Communicative competence: Some roles of comprehensible input and comprehensible output in its development. In S. Gass & C. Madden (Eds.), Input in second language acquisition (pp. 235–253). Newbury House.",
  "Sweller, J., & Cooper, G. A. (1985). The use of worked examples as a substitute for problem solving in learning algebra. Cognition and Instruction, 2(1), 59–89.",
  "Thomson, R. I. (2018). High variability [pronunciation] training (HVPT): A proven technique about which every language teacher and learner ought to know. Journal of Second Language Pronunciation, 4(2), 208–231.",
  "Wilson, R. C., Shenhav, A., Straccia, M., & Cohen, J. D. (2019). The eighty five percent rule for optimal learning. Nature Communications, 10, 4646.",
];

/**
 * The science: what research on memory and on learning a second language
 * finds, what the app does because of it, and the papers it comes from.
 * A page under Settings, beside How to use.
 */
export function Science({ onBack }: { onBack?: () => void }) {
  return (
    // Spec: LRN-19
    <Screen title="The science" subtitle="What research says, and why" onBack={onBack} nav={false}>
      <Part title="Why it works this way">
        <P>
          {`${APP} is built from what research on memory and on learning a second language finds works. Each finding
          below says what was found, what the app does about it, and where it comes from; the papers are listed at the
          end. Where research is still argued over, the app takes the well-tested side and keeps it simple.`}
        </P>
      </Part>

      <Part title="Remembering">
        <Finding title="Spread it out." cite="Ebbinghaus, 1885; Cepeda et al., 2006, 2008">
          Practice spread over days is remembered far longer than the same practice in one go, and the best gap grows
          with how long you want to keep it. Every lesson comes back on its own schedule, further apart each time it is
          passed after a longer gap, and the last stretch to mastered needs a second day.
        </Finding>
        <Finding title="Recall it, don't reread it." cite="Roediger & Karpicke, 2006; Karpicke & Roediger, 2008">
          Pulling something out of memory strengthens it more than seeing it again. A word or sentence is only shown to
          be read the first time; after that every card asks you to recall or recognise it.
        </Finding>
        <Finding title="A little hard is good." cite="Bjork, 1994; Wilson et al., 2019">
          Learning is best when it is hard enough to need effort: in models of learning, around 85% right. A drill
          passes at 85%, and its cards get harder as their words become known.
        </Finding>
        <Finding title="Mix it up." cite="Rohrer & Taylor, 2007; Kornell & Bjork, 2008">
          Mixing kinds of practice, instead of doing all of one kind together, makes you tell them apart and keeps more. A
          drill mixes kinds of card and shuffles the words you have met.
        </Finding>
        <Finding title="A miss is a lesson too." cite="Kornell, Hays & Bjork, 2009">
          Trying and failing, then seeing the answer, helps you learn it. A miss brings the word or lesson back sooner
          and takes nothing away.
        </Finding>
        <Finding title="Keep it warm." cite="Bahrick et al., 1993; Bahrick, 1984">
          Words reviewed now and then over years are kept for decades; words left alone fade, fastest at first. A
          mastered lesson stays mastered, but its words still come back now and then.
        </Finding>
      </Part>

      <Part title={`Learning ${LANGUAGE}`}>
        <Finding title="Understand before you produce." cite="Nation, 2013; Laufer, 1998">
          {`You recognise a word long before you can say it. A word's cards go from recognising it to producing it, a
          step up for each day without a miss and a step down after one.`}
        </Finding>
        <Finding title="Grammar comes in an order." cite="Pienemann, 1998">
          {`Learners can only build what their processing is ready for. You choose a word's form, such as ${FORMS},
          only from A2 (between two forms) and from every form only from B1; at A1 a sentence's forms are given and
          you build its order.`}
        </Finding>
        <Finding title="Input just above your level." cite="Krashen, 1982">
          {`You learn from ${LANGUAGE} you can mostly understand. A course's core lessons stay at its level, a lesson
          beyond it is marked a challenge, and a writing partner writes at its lesson's level.`}
        </Finding>
        <Finding title="Say what you mean." cite="Swain, 1985">
          {`Having to get a point across makes you notice what you can't yet say. A writing lesson has you make yourself
          understood to a partner who knows only ${LANGUAGE}, with help that steps back as you pass.`}
        </Finding>
        <Finding title="Know at once, and see how." cite="Hattie & Timperley, 2007; Li, 2010; Sweller & Cooper, 1985">
          Feedback right away, saying what was wrong, works; so do worked examples. Every card is judged as soon as it is
          answered, a miss shows and reads the right answer, and a missed word is shown in example sentences. An answer
          one slip off counts as almost right.
        </Finding>
        <Finding title="Train the ear." cite="Logan, Lively & Pisoni, 1991; Thomson, 2018">
          {`Hearing many words that differ in one sound teaches the ear to tell them apart. Lessons have rounds of sound
          pairs (such as ${SOUNDS}), built from their own words.`}
        </Finding>
        <Finding title="Word and picture." cite="Paivio, 1986">
          A word learnt with a picture has two ways back into memory. Concrete words can be learnt from drawings, and a
          place's words where the things are in one drawing of it.
        </Finding>
        <Finding title="Your reasons." cite="Dörnyei, 2001">
          {`Learning that serves your own goals keeps you going. Every course is built on what you asked to learn
          ${LANGUAGE} for.`}
        </Finding>
      </Part>

      <Section title="References">
        <Card>
          <Stack gap={2}>
            {REFERENCES.map((reference) => (
              <Text key={reference} as="p" variant="small" tone="dim">
                {reference}
              </Text>
            ))}
          </Stack>
        </Card>
      </Section>
    </Screen>
  );
}
