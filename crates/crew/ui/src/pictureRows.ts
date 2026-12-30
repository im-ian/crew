export type PictureRow = {
  reply: (path: string) => void;
  /** This picture's bookmark; null where none is taken. */
  bookmark: (path: string) => { on: boolean; toggle: () => void } | null;
};

/** A picture group on screen, and what one of its pictures can do alone. */
export const pictureRows = new WeakMap<Element, PictureRow>();
