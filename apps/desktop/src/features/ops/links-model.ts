// The words of two copy questions (DESIGN Part II): links in what's copied
// (`copying.links` "Links when copying between places"), and a target folder that isn't
// there or whose path is longer than Windows takes.
import type { Question_Serialize as Question } from "../../bindings";

export type LinksQuestion = Extract<Question, { kind: "links" }>;
export type MissingTargetQuestion = Extract<
  Question,
  { kind: "missingTarget" }
>;

export function linksWords(question: LinksQuestion): {
  title: string;
  intro: string;
  more: string | null;
} {
  const count = question.links.length + question.more;
  const isOne = count === 1;
  return {
    title: isOne
      ? `“${question.links[0] ?? ""}” is a link`
      : `${count} links are in what's copied`,
    intro: isOne
      ? "Copy what it points at in its place, make the same link there, or skip it."
      : "Copy what they point at in their place, make the same links there, or skip them.",
    more: question.more > 0 ? `…and ${question.more} more` : null,
  };
}

export function missingTargetWords(question: MissingTargetQuestion): {
  title: string;
  message: string;
} {
  return {
    title: `“${question.folder}” isn't there`,
    message: question.long
      ? "Its path is longer than the 260 characters Windows takes, so some programs can't open what's put in it. Create it anyway, or shorten the path."
      : "Create it, then copy into it?",
  };
}
