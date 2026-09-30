/**
 * Elevation shadows. Figma uses subtle low-opacity drops (radii 5/11/22/34/36)
 * — values below follow the measured specimens. Dark mode deepens color only.
 */
export interface Shadow {
  offsetY: number;
  blur: number;
  color: string;
}

export const lightElevation = {
  none: { offsetY: 0, blur: 0, color: "rgba(13,18,28,0)" },
  sm: { offsetY: 5, blur: 9, color: "rgba(10,15,26,0.05)" },
  md: { offsetY: 6, blur: 11, color: "rgba(13,18,28,0.05)" },
  lg: { offsetY: 8, blur: 22, color: "rgba(13,18,28,0.08)" },
  xl: { offsetY: 12, blur: 36, color: "rgba(13,18,28,0.14)" },
} as const;

export const darkElevation = {
  none: { offsetY: 0, blur: 0, color: "rgba(0,0,0,0)" },
  sm: { offsetY: 5, blur: 9, color: "rgba(0,0,0,0.24)" },
  md: { offsetY: 6, blur: 11, color: "rgba(0,0,0,0.28)" },
  lg: { offsetY: 8, blur: 22, color: "rgba(0,0,0,0.36)" },
  xl: { offsetY: 12, blur: 36, color: "rgba(0,0,0,0.5)" },
} as const;

export type ElevationToken = keyof typeof lightElevation;
