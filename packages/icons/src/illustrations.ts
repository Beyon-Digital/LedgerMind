/** LedgerMind paper studio: theme-aware artwork shared by DOM and native SVG.
 * Coordinates are authored here once. No monetary values are depicted. */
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

const ground: IllustrationPath[] = [
  { d: "M28 149H212", stroke: "line" },
  { d: "M42 155H75M182 155H198", stroke: "line", opacity: 0.6 },
];
const document: IllustrationPath[] = [
  { d: "M76 29H144L164 49V132H76Z", fill: "paper", stroke: "line" },
  { d: "M144 29V49H164", fill: "surface", stroke: "line" },
  { d: "M91 61H139M91 70H126", stroke: "ink", opacity: 0.55 },
  { d: "M91 85H149M91 96H149M91 107H123", stroke: "line" },
];
const artwork = (paths: IllustrationPath[]): IllustrationArtwork => ({
  viewBox: "0 0 240 180",
  paths: [...ground, ...paths],
});

export const illustrationArtwork: Record<
  IllustrationName,
  IllustrationArtwork
> = {
  documents: artwork([
    {
      d: "M40 75H91L104 87H199V137Q199 145 191 145H48Q40 145 40 137Z",
      fill: "tint",
      stroke: "accent",
    },
    { d: "M65 40L136 31L151 132L80 141Z", fill: "surface", stroke: "line" },
    ...document,
    {
      d: "M47 100H102L113 91H205L195 140Q194 145 187 145H53Z",
      fill: "paper",
      stroke: "line",
    },
    { d: "M64 118H112M64 127H94", stroke: "line" },
    { d: "M173 102V128M160 115H186", stroke: "accent", strokeWidth: 3 },
    {
      d: "M40 48H54M47 41V55M186 47H196M191 42V52",
      stroke: "accent",
      opacity: 0.65,
    },
  ]),
  banking: artwork([
    { d: "M44 72L111 38L177 72Z", fill: "tint", stroke: "accent" },
    { d: "M52 80H168V139H52Z", fill: "paper", stroke: "line" },
    {
      d: "M69 88V123M96 88V123M123 88V123M150 88V123",
      stroke: "ink",
      strokeWidth: 4,
    },
    { d: "M44 139H178M60 130H161", stroke: "line", strokeWidth: 3 },
    { d: "M108 57H114", stroke: "accent", strokeWidth: 4 },
    {
      d: "M160 90H204V145L197 141L189 145L182 141L175 145L168 141L160 145Z",
      fill: "paper",
      stroke: "line",
    },
    { d: "M171 105H193M171 113H188", stroke: "line" },
    { d: "M173 129L180 135L192 122", stroke: "accent", strokeWidth: 3 },
    { d: "M36 39H48M42 33V45M195 65H205", stroke: "accent", opacity: 0.65 },
  ]),
  welcome: artwork([
    {
      d: "M41 53Q81 41 120 57Q159 41 199 53V138Q159 126 120 142Q81 126 41 138Z",
      fill: "paper",
      stroke: "line",
    },
    { d: "M120 57V142", stroke: "line" },
    { d: "M56 68Q81 61 104 69M56 81H101M56 94H89M56 115H103", stroke: "line" },
    { d: "M136 81H183M136 94H168M136 115H181", stroke: "line" },
    { d: "M132 40L143 51L169 24", stroke: "accent", strokeWidth: 4 },
    {
      d: "M72 24H84M78 18V30M206 90H218M212 84V96",
      stroke: "accent",
      opacity: 0.6,
    },
    { d: "M29 128V145H56", stroke: "accent", opacity: 0.6 },
  ]),
  tasks: artwork([
    {
      d: "M66 36H164Q171 36 171 43V141H59V43Q59 36 66 36Z",
      fill: "surface",
      stroke: "line",
    },
    { d: "M71 45H159V135H71Z", fill: "paper", stroke: "line" },
    { d: "M96 30H133V46H96Z", fill: "tint", stroke: "accent" },
    {
      d: "M84 65L88 69L96 60M84 88L88 92L96 83",
      stroke: "accent",
      strokeWidth: 2.5,
    },
    { d: "M106 65H146M106 88H146M106 111H132", stroke: "line" },
    { d: "M84 106H94V116H84Z", stroke: "line" },
    {
      d: "M160 99A24 24 0 1 1 160 147A24 24 0 1 1 160 99Z",
      fill: "tint",
      stroke: "accent",
    },
    { d: "M148 123L157 131L173 114", stroke: "accent", strokeWidth: 3.5 },
    {
      d: "M35 76H47M41 70V82M194 49H206M200 43V55",
      stroke: "accent",
      opacity: 0.6,
    },
  ]),
  ask: artwork([
    { d: "M45 58L115 48L127 135L57 145Z", fill: "surface", stroke: "line" },
    { d: "M56 43H128L144 59V137H56Z", fill: "paper", stroke: "line" },
    {
      d: "M128 43V59H144M71 73H116M71 86H104M71 112H118M71 123H98",
      stroke: "line",
    },
    {
      d: "M122 34H194Q205 34 205 45V88Q205 99 194 99H159L142 112V99H122Q111 99 111 88V45Q111 34 122 34Z",
      fill: "tint",
      stroke: "accent",
    },
    { d: "M132 57H184M132 69H174M132 81H157", stroke: "accent", opacity: 0.65 },
    { d: "M166 124H197M181 109V139", stroke: "accent", strokeWidth: 2.5 },
    { d: "M34 39H44M39 34V44", stroke: "accent", opacity: 0.6 },
  ]),
  success: artwork([
    ...document,
    {
      d: "M155 89A30 30 0 1 1 155 149A30 30 0 1 1 155 89Z",
      fill: "tint",
      stroke: "accent",
    },
    { d: "M140 119L151 130L173 107", stroke: "accent", strokeWidth: 4 },
    {
      d: "M48 60L56 64M54 37L59 45M184 49L190 41M194 70L204 67M47 107H56",
      stroke: "accent",
      opacity: 0.65,
    },
  ]),
  security: artwork([
    {
      d: "M54 55L118 30L182 55V91Q182 128 118 149Q54 128 54 91Z",
      fill: "tint",
      stroke: "accent",
    },
    {
      d: "M67 64L118 44L169 64V91Q169 117 118 135Q67 117 67 91Z",
      fill: "paper",
      stroke: "line",
    },
    { d: "M98 83V73A20 20 0 0 1 138 73V83", stroke: "ink", strokeWidth: 3 },
    {
      d: "M93 83H143V116H93Z",
      fill: "paper",
      stroke: "accent",
      strokeWidth: 2,
    },
    { d: "M118 96V103", stroke: "accent", strokeWidth: 4 },
    {
      d: "M31 81H43M37 75V87M192 45H204M198 39V51M192 120H200",
      stroke: "accent",
      opacity: 0.6,
    },
  ]),
};
