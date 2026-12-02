/** Tabs show as spaces: some fonts draw a tab as a box (transcript §8). */
export const untab = (text: string): string => text.replaceAll("\t", "    ");
