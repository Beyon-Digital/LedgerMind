/** Ledger studio plates. Folded tabs, registration marks and ruled source
 * papers form a single theme-aware vector language shared by web and native.
 * These are decorative records, never charts or invented financial figures. */
export type IllustrationName =
  | "documents"
  | "banking"
  | "welcome"
  | "tasks"
  | "ask"
  | "success"
  | "security";

export type IllustrationTone =
  | "paper"
  | "surface"
  | "line"
  | "ink"
  | "accent"
  | "tint";
export interface IllustrationPath {
  d: string;
  fill?: IllustrationTone;
  stroke?: IllustrationTone;
  strokeWidth?: number;
  opacity?: number;
}
export interface IllustrationArtwork {
  viewBox: string;
  paths: readonly IllustrationPath[];
}

const path = (
  d: string,
  fill?: IllustrationTone,
  stroke?: IllustrationTone,
  strokeWidth = 1.5,
  opacity = 1,
): IllustrationPath => ({ d, fill, stroke, strokeWidth, opacity });
const rule = (
  d: string,
  stroke: IllustrationTone = "line",
  strokeWidth = 1.5,
): IllustrationPath => path(d, undefined, stroke, strokeWidth);
const plate = (paths: IllustrationPath[]): IllustrationArtwork => ({
  viewBox: "0 0 240 180",
  paths: [
    path("M32 145L124 122L215 144L122 166Z", "tint", undefined, 0, 0.45),
    ...paths,
  ],
});
const registration: IllustrationPath[] = [
  path("M37 37H42V42H37Z", "accent"),
  rule("M44 40H63", "line"),
  rule("M192 122H211M201.5 112.5V131.5", "line"),
];
const sourcePaper: IllustrationPath[] = [
  path("M74 25H134L154 45V135H74Z", "paper", "line"),
  path("M134 25V45H154Z", "tint", "accent"),
  path("M88 46H96V54H88Z", "accent"),
  rule("M103 48H125M103 53H118", "ink"),
  rule("M88 69H140M88 80H140M88 91H140M88 102H140M88 113H122"),
  rule("M129 65V117"),
];

export const illustrationArtwork: Record<
  IllustrationName,
  IllustrationArtwork
> = {
  documents: plate([
    ...registration,
    path("M43 79L103 65L190 86V140L128 157L43 135Z", "surface", "line"),
    path("M58 40L120 30L137 141L75 151Z", "tint", "line"),
    ...sourcePaper,
    path("M100 53H158L175 70V141L100 153Z", "paper", "line"),
    path("M158 53V70H175Z", "tint", "accent"),
    rule("M114 83H158M114 93H158M114 103H146M114 123H136"),
    path(
      "M39 103L95 116L111 108L198 125L182 151L128 163L43 142Z",
      "paper",
      "line",
    ),
    path("M95 116L111 108L147 115L130 125Z", "tint", "accent"),
    rule("M58 127L89 134M58 134L78 138"),
    path("M162 130L178 134L174 143L159 139Z", "accent"),
  ]),
  banking: plate([
    ...registration,
    path("M47 58L109 41L171 58V136L109 154L47 137Z", "surface", "line"),
    path("M47 58L109 75L171 58L109 41Z", "tint", "accent"),
    path("M58 73L99 84V134L58 123Z", "paper", "line"),
    rule("M69 82V122M80 85V125M91 88V128", "ink", 2),
    rule("M54 130L104 144M54 135L104 149", "line"),
    path("M111 88L180 70L198 82V134L129 153L111 141Z", "paper", "line"),
    path("M180 70V86L198 82Z", "tint", "accent"),
    rule("M125 101L181 86M125 112L181 97M125 123L160 114"),
    rule("M165 119L171 125L184 109", "accent", 3),
    path("M96 28H124V42L110 46L96 42Z", "accent"),
    rule("M103 34H117M103 38H113", "paper"),
  ]),
  welcome: plate([
    path("M38 52L113 34L202 55V143L125 161L38 139Z", "surface", "line"),
    path("M38 46L113 28L202 49V137L125 155L38 133Z", "paper", "line"),
    path("M113 28L125 47V155L113 136Z", "tint", "line"),
    rule("M51 62L99 50M51 74L101 62M51 86L101 74M51 98L101 86M51 110L82 102"),
    rule(
      "M139 65L186 76M139 77L186 88M139 89L186 100M139 101L168 108M139 124L185 135",
    ),
    rule("M90 54V120M174 79V131"),
    path("M145 35L164 39V74L154 65L145 69Z", "accent"),
    rule("M151 46L158 48M151 51L158 53", "paper"),
    path("M52 39L58 37.5V44L52 45.5Z", "accent"),
    rule("M38 153H65M51.5 149V157M198 29V39M193 34H203", "line"),
  ]),
  tasks: plate([
    ...registration,
    path("M52 52L112 37L135 132L75 147Z", "tint", "line"),
    path("M80 31H153L171 49V139H80Z", "surface", "line"),
    path("M70 37H143L161 55V145H70Z", "paper", "line"),
    path("M143 37V55H161Z", "tint", "accent"),
    path("M85 58H92V65H85Z", "accent"),
    rule(
      "M103 61H130M85 78H94V87H85ZM103 82H143M85 103H94V112H85ZM103 107H137",
    ),
    rule("M86.5 81.5L90 85L98 75.5", "accent", 2),
    path("M142 101H188L200 113V147H142Z", "tint", "accent"),
    path("M188 101V113H200Z", "paper", "accent"),
    rule("M155 127L165 137L186 116", "accent", 3),
    rule("M85 129H121"),
    path("M105 26H131V41H105Z", "accent"),
    rule("M111 32H125", "paper"),
  ]),
  ask: plate([
    path("M42 65L100 51L117 133L59 147Z", "tint", "line"),
    ...sourcePaper,
    path("M121 38H187L202 53V101H165L149 115V101H121Z", "tint", "accent"),
    path("M187 38V53H202Z", "paper", "accent"),
    rule("M134 54H151M134 61H145", "accent"),
    path("M164 50L168 60L178 64L168 68L164 78L160 68L150 64L160 60Z", "accent"),
    rule("M136 85H183", "accent"),
    rule("M154 121V135H181V147", "accent", 1.8),
    path("M175 144H187V156H175Z", "paper", "accent"),
    path("M179 148H183V152H179Z", "accent"),
    rule("M44 39H62M53 30V48"),
  ]),
  success: plate([
    path("M58 40L120 28L143 135L81 149Z", "tint", "line"),
    ...sourcePaper,
    path("M132 89L166 80L197 93V127L165 153L132 136Z", "tint", "accent"),
    path("M140 96L166 89L189 99V123L165 143L140 131Z", "paper", "line"),
    rule("M150 116L161 127L181 105", "accent", 3.5),
    rule(
      "M43 94H58M50.5 86.5V101.5M173 42L178 33M190 54L200 51M178 67H190",
      "line",
    ),
    path("M51 52H56V57H51ZM197 75H201V79H197Z", "accent"),
  ]),
  security: plate([
    ...registration,
    path("M58 46L118 29L183 49V137L120 156L58 136Z", "tint", "line"),
    path("M58 46L120 65L183 49L118 29Z", "surface", "line"),
    path("M120 65L183 49V137L120 156Z", "paper", "accent"),
    path("M69 64L107 75V127L69 116Z", "paper", "line"),
    rule("M76 77L100 84M76 87L100 94M76 97L90 101"),
    rule("M139 104V94Q139 80 151 77Q164 74 164 88V97", "accent", 2.5),
    path("M134 104L169 94V124L134 134Z", "tint", "accent"),
    path("M149 109L155 107V113L153 114V121L151 121.5V115L149 115.5Z", "accent"),
    rule("M126 72V145M177 59V130", "line"),
    path("M103 23L110 21V27L103 29Z", "accent"),
  ]),
};
