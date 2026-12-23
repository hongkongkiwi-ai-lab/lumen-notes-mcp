import type { Extension as FromMarkdownExtension, Token } from "mdast-util-from-markdown";
import { codes } from "micromark-util-symbol";
import type { Code, Construct, Extension, State, Tokenizer } from "micromark-util-types";

declare module "micromark-util-types" {
  interface TokenTypeMap {
    wikilink: "wikilink";
    wikilinkMarker: "wikilinkMarker";
    wikilinkId: "wikilinkId";
    wikilinkSeparator: "wikilinkSeparator";
    wikilinkText: "wikilinkText";
    embed: "embed";
    embedMarker: "embedMarker";
    embedId: "embedId";
    embedSeparator: "embedSeparator";
    embedText: "embedText";
    tag: "tag";
    tagMarker: "tagMarker";
    tagName: "tagName";
    priority: "priority";
    priorityMarker: "priorityMarker";
    priorityLevel: "priorityLevel";
  }
}

declare module "mdast" {
  interface WikilinkNode {
    type: "wikilink";
    value: string;
    data: { id: string; text?: string };
  }
  interface EmbedNode {
    type: "embed";
    value: string;
    data: { id: string; text?: string };
  }
  interface TagNode {
    type: "tag";
    value: string;
    data: { name: string };
  }
  interface PriorityNode {
    type: "priority";
    value: string;
    data: { level: 1 | 2 | 3 };
  }

  interface StaticPhrasingContentMap {
    wikilink: WikilinkNode;
    embed: EmbedNode;
    tag: TagNode;
    priority: PriorityNode;
  }
}

function isFileNameChar(code: Code): boolean {
  if (code === null) return false;
  return (
    (code >= codes.digit0 && code <= codes.digit9) ||
    (code >= codes.uppercaseA && code <= codes.uppercaseZ) ||
    (code >= codes.lowercaseA && code <= codes.lowercaseZ) ||
    code === codes.dash ||
    code === codes.underscore ||
    code === codes.dot ||
    code === codes.tilde ||
    code === codes.exclamationMark ||
    code === codes.dollarSign ||
    code === codes.ampersand ||
    code === codes.apostrophe ||
    code === codes.leftParenthesis ||
    code === codes.rightParenthesis ||
    code === codes.asterisk ||
    code === codes.plusSign ||
    code === codes.comma ||
    code === codes.semicolon ||
    code === codes.atSign ||
    code === codes.leftCurlyBrace ||
    code === codes.rightCurlyBrace ||
    code === codes.space ||
    code === codes.slash
  );
}

function isSeparatorChar(code: Code): boolean {
  return code === codes.verticalBar;
}

function isClosingMarkerChar(code: Code): boolean {
  return code === codes.rightSquareBracket;
}

function isTextChar(code: Code): boolean {
  return (
    code !== codes.eof &&
    code !== codes.carriageReturn &&
    code !== codes.lineFeed &&
    code !== codes.carriageReturnLineFeed &&
    code !== codes.rightSquareBracket
  );
}

export function wikilink(): Extension {
  const tokenize: Tokenizer = (effects, ok, nok) => {
    const enter: State = (code) => {
      if (code === codes.leftSquareBracket) {
        effects.enter("wikilink");
        effects.enter("wikilinkMarker");
        effects.consume(code);
        return exitOpeningMarker;
      }
      return nok(code);
    };

    const exitOpeningMarker: State = (code) => {
      if (code === codes.leftSquareBracket) {
        effects.consume(code);
        effects.exit("wikilinkMarker");
        return enterId;
      }
      return nok(code);
    };

    const enterId: State = (code) => {
      if (isFileNameChar(code)) {
        effects.enter("wikilinkId");
        effects.consume(code);
        return continueId;
      }
      return nok(code);
    };

    const continueId: State = (code) => {
      if (isFileNameChar(code)) {
        effects.consume(code);
        return continueId;
      }
      if (isSeparatorChar(code)) {
        effects.exit("wikilinkId");
        effects.enter("wikilinkSeparator");
        effects.consume(code);
        effects.exit("wikilinkSeparator");
        return enterText;
      }
      if (isClosingMarkerChar(code)) {
        effects.exit("wikilinkId");
        effects.enter("wikilinkMarker");
        effects.consume(code);
        return exitClosingMarker;
      }
      return nok(code);
    };

    const enterText: State = (code) => {
      if (isTextChar(code)) {
        effects.enter("wikilinkText");
        effects.consume(code);
        return continueText;
      }
      return nok(code);
    };

    const continueText: State = (code) => {
      if (isTextChar(code)) {
        effects.consume(code);
        return continueText;
      }
      if (isClosingMarkerChar(code)) {
        effects.exit("wikilinkText");
        effects.enter("wikilinkMarker");
        effects.consume(code);
        return exitClosingMarker;
      }
      return nok(code);
    };

    const exitClosingMarker: State = (code) => {
      if (isClosingMarkerChar(code)) {
        effects.consume(code);
        effects.exit("wikilinkMarker");
        effects.exit("wikilink");
        return ok;
      }
      return nok(code);
    };

    return enter;
  };

  const construct: Construct = {
    name: "wikilink",
    tokenize,
  };

  return {
    text: {
      [codes.leftSquareBracket]: construct,
    },
  };
}

export function wikilinkFromMarkdown(): FromMarkdownExtension {
  let id: string | undefined;
  let text: string | undefined;

  return {
    enter: {
      wikilink(token: Token) {
        this.enter(
          { type: "wikilink", value: "", data: { id: "" } } as unknown as Parameters<
            typeof this.enter
          >[0],
          token,
        );
      },
      wikilinkId() {
        id = undefined;
      },
      wikilinkText() {
        text = undefined;
      },
    },
    exit: {
      wikilinkId(token: Token) {
        id = this.sliceSerialize(token);
      },
      wikilinkText(token: Token) {
        text = this.sliceSerialize(token);
      },
      wikilink(token: Token) {
        const node = this.stack[this.stack.length - 1] as unknown as {
          type: string;
          data: { id: string; text?: string };
        };
        if (node.type === "wikilink") {
          node.data.id = id ?? "";
          if (text !== undefined) {
            node.data.text = text;
          }
        }
        this.exit(token);
        id = undefined;
        text = undefined;
      },
    },
  };
}

export function embed(): Extension {
  const tokenize: Tokenizer = (effects, ok, nok) => {
    const enter: State = (code) => {
      if (code === codes.exclamationMark) {
        effects.enter("embed");
        effects.enter("embedMarker");
        effects.consume(code);
        return enterFirstBracket;
      }
      return nok(code);
    };

    const enterFirstBracket: State = (code) => {
      if (code === codes.leftSquareBracket) {
        effects.consume(code);
        return exitOpeningMarker;
      }
      return nok(code);
    };

    const exitOpeningMarker: State = (code) => {
      if (code === codes.leftSquareBracket) {
        effects.consume(code);
        effects.exit("embedMarker");
        return enterId;
      }
      return nok(code);
    };

    const enterId: State = (code) => {
      if (isFileNameChar(code)) {
        effects.enter("embedId");
        effects.consume(code);
        return continueId;
      }
      return nok(code);
    };

    const continueId: State = (code) => {
      if (isFileNameChar(code)) {
        effects.consume(code);
        return continueId;
      }
      if (isSeparatorChar(code)) {
        effects.exit("embedId");
        effects.enter("embedSeparator");
        effects.consume(code);
        effects.exit("embedSeparator");
        return enterText;
      }
      if (isClosingMarkerChar(code)) {
        effects.exit("embedId");
        effects.enter("embedMarker");
        effects.consume(code);
        return exitClosingMarker;
      }
      return nok(code);
    };

    const enterText: State = (code) => {
      if (isTextChar(code)) {
        effects.enter("embedText");
        effects.consume(code);
        return continueText;
      }
      return nok(code);
    };

    const continueText: State = (code) => {
      if (isTextChar(code)) {
        effects.consume(code);
        return continueText;
      }
      if (isClosingMarkerChar(code)) {
        effects.exit("embedText");
        effects.enter("embedMarker");
        effects.consume(code);
        return exitClosingMarker;
      }
      return nok(code);
    };

    const exitClosingMarker: State = (code) => {
      if (isClosingMarkerChar(code)) {
        effects.consume(code);
        effects.exit("embedMarker");
        effects.exit("embed");
        return ok;
      }
      return nok(code);
    };

    return enter;
  };

  const construct: Construct = {
    name: "embed",
    tokenize,
  };

  return {
    text: {
      [codes.exclamationMark]: construct,
    },
  };
}

export function embedFromMarkdown(): FromMarkdownExtension {
  let id: string | undefined;
  let text: string | undefined;

  return {
    enter: {
      embed(token: Token) {
        this.enter(
          { type: "embed", value: "", data: { id: "" } } as unknown as Parameters<
            typeof this.enter
          >[0],
          token,
        );
      },
      embedId() {
        id = undefined;
      },
      embedText() {
        text = undefined;
      },
    },
    exit: {
      embedId(token: Token) {
        id = this.sliceSerialize(token);
      },
      embedText(token: Token) {
        text = this.sliceSerialize(token);
      },
      embed(token: Token) {
        const node = this.stack[this.stack.length - 1] as unknown as {
          type: string;
          data: { id: string; text?: string };
        };
        if (node.type === "embed") {
          node.data.id = id ?? "";
          if (text !== undefined) {
            node.data.text = text;
          }
        }
        this.exit(token);
        id = undefined;
        text = undefined;
      },
    },
  };
}

function isTagAlphaChar(code: Code): boolean {
  if (code === null) return false;
  return (
    (code >= codes.lowercaseA && code <= codes.lowercaseZ) ||
    (code >= codes.uppercaseA && code <= codes.uppercaseZ) ||
    (code >= 0x00c0 && code <= 0x00d6) ||
    (code >= 0x00d8 && code <= 0x00f6) ||
    (code >= 0x00f8 && code <= 0x00ff) ||
    (code >= 0x0100 && code <= 0x017f) ||
    (code >= 0x0180 && code <= 0x024f) ||
    (code >= 0x0370 && code <= 0x03ff) ||
    (code >= 0x0400 && code <= 0x04ff) ||
    (code >= 0x0530 && code <= 0x058f) ||
    (code >= 0x0590 && code <= 0x05ff) ||
    (code >= 0x0600 && code <= 0x06ff) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xac00 && code <= 0xd7af)
  );
}

function isTagNameChar(code: Code): boolean {
  if (code === null) return false;
  return (
    isTagAlphaChar(code) ||
    (code >= codes.digit0 && code <= codes.digit9) ||
    code === codes.underscore ||
    code === codes.dash ||
    code === codes.slash
  );
}

export function tag(): Extension {
  const tokenize: Tokenizer = function (effects, ok, nok) {
    const self = this;

    const enter: State = (code) => {
      // Avoid treating URL fragments or mid-word '#' (e.g. foo#bar) as tags
      const prev = self.previous;
      if (
        prev !== null &&
        prev !== codes.eof &&
        prev !== codes.space &&
        prev !== codes.horizontalTab &&
        prev !== codes.carriageReturn &&
        prev !== codes.lineFeed &&
        prev !== codes.carriageReturnLineFeed &&
        prev !== codes.leftParenthesis &&
        prev !== codes.leftSquareBracket &&
        prev !== codes.comma &&
        prev !== codes.semicolon
      ) {
        return nok(code);
      }

      if (code === codes.numberSign) {
        effects.enter("tag");
        effects.enter("tagMarker");
        effects.consume(code);
        effects.exit("tagMarker");
        return enterName;
      }
      return nok(code);
    };

    const enterName: State = (code) => {
      if (isTagAlphaChar(code)) {
        effects.enter("tagName");
        effects.consume(code);
        return continueName;
      }
      return nok(code);
    };

    const continueName: State = (code) => {
      if (isTagNameChar(code)) {
        effects.consume(code);
        return continueName;
      }
      effects.exit("tagName");
      effects.exit("tag");
      return ok(code);
    };

    return enter;
  };

  const construct: Construct = {
    name: "tag",
    tokenize,
  };

  return {
    text: {
      [codes.numberSign]: construct,
    },
  };
}

export function tagFromMarkdown(): FromMarkdownExtension {
  let name: string | undefined;

  return {
    enter: {
      tag(token: Token) {
        this.enter(
          { type: "tag", value: "", data: { name: "" } } as unknown as Parameters<
            typeof this.enter
          >[0],
          token,
        );
      },
      tagName() {
        name = undefined;
      },
    },
    exit: {
      tagName(token: Token) {
        name = this.sliceSerialize(token);
      },
      tag(token: Token) {
        const node = this.stack[this.stack.length - 1] as unknown as {
          type: string;
          value: string;
          data: { name: string };
        };
        if (node.type === "tag") {
          node.data.name = name ?? "";
          node.value = `#${name ?? ""}`;
        }
        this.exit(token);
        name = undefined;
      },
    },
  };
}

export function priority(): Extension {
  const tokenize: Tokenizer = (effects, ok, nok) => {
    const enter: State = (code) => {
      if (code === codes.exclamationMark) {
        effects.enter("priority");
        effects.enter("priorityMarker");
        effects.consume(code);
        return consumeSecondMarker;
      }
      return nok(code);
    };

    const consumeSecondMarker: State = (code) => {
      if (code === codes.exclamationMark) {
        effects.consume(code);
        effects.exit("priorityMarker");
        return consumeLevel;
      }
      return nok(code);
    };

    const consumeLevel: State = (code) => {
      if (code === codes.digit1 || code === codes.digit2 || code === codes.digit3) {
        effects.enter("priorityLevel");
        effects.consume(code);
        effects.exit("priorityLevel");
        return afterLevel;
      }
      return nok(code);
    };

    const afterLevel: State = (code) => {
      // Ensure priority token is not followed immediately by another digit/word char
      if (
        code === null ||
        code === codes.eof ||
        code === codes.space ||
        code === codes.horizontalTab ||
        code === codes.carriageReturn ||
        code === codes.lineFeed ||
        code === codes.carriageReturnLineFeed
      ) {
        effects.exit("priority");
        return ok(code);
      }
      return nok(code);
    };

    return enter;
  };

  const construct: Construct = {
    name: "priority",
    tokenize,
  };

  return {
    text: {
      [codes.exclamationMark]: construct,
    },
  };
}

export function priorityFromMarkdown(): FromMarkdownExtension {
  let level: 1 | 2 | 3 = 1;

  return {
    enter: {
      priority(token: Token) {
        this.enter(
          { type: "priority", value: "", data: { level: 1 } } as unknown as Parameters<
            typeof this.enter
          >[0],
          token,
        );
      },
    },
    exit: {
      priorityLevel(token: Token) {
        const parsed = parseInt(this.sliceSerialize(token), 10);
        if (parsed === 1 || parsed === 2 || parsed === 3) {
          level = parsed;
        }
      },
      priority(token: Token) {
        const node = this.stack[this.stack.length - 1] as unknown as {
          type: string;
          value: string;
          data: { level: 1 | 2 | 3 };
        };
        if (node.type === "priority") {
          node.data.level = level;
          node.value = `!!${level}`;
        }
        this.exit(token);
      },
    },
  };
}
