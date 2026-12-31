export type Player = 0 | 1;
export type GameFormat =
  | { variant: "Constructed" }
  | { variant: "Casual" }
  | { variant: "Limited" };
export type DeckZone = "Avatar" | "Spellbook" | "Atlas" | "Collection";
export type Element = "Air" | "Earth" | "Fire" | "Water";
export type Region =
  | { variant: "Surface" }
  | { variant: "Underground" }
  | { variant: "Underwater" }
  | { variant: "Void" };
export type DeckChoice = { variant: "Spellbook" } | { variant: "Atlas" };

/** A catalogue ID. A copy with a game serial or registration mark is `[id, serial, mark]`. */
export type Card = number | [id: number, serial: number, mark: number];

export interface Loc {
  sq: number;
  region: Region;
}

export type EntityRef =
  | { unit: number }
  | { artifact: number }
  | { aura: number }
  | { site: number };

export type Placement =
  | { loc: Loc }
  | { square: number }
  | { area: number };

export type Zone =
  | "spellbook"
  | "atlas"
  | "hand"
  | { realm: Placement }
  | "cemetery"
  | "banished"
  | "collection"
  | "removed";

export type ChoiceSource =
  | { type: "realm"; entity: EntityRef }
  | { type: "hand"; index: number }
  | { type: "cemetery"; owner: Player; index: number }
  | { type: "collection"; card: Card }
  | { type: "deck"; deck: DeckChoice }
  | { type: "stolen"; index: number }
  | { type: "prompt" };

/** Opaque route. Read the destinations from `routeExtensionsJson`. */
export type MovePath = string;

export interface RouteExtension {
  path: MovePath;
  destination: Loc;
}

/** One entry of a decision's `cargo` array. */
export interface CargoMenu {
  carrier: number;
  pickup: boolean;
  artifacts: number[];
  passengers: number[];
  passenger_limit: number;
}

export type Choice =
  | { Visible: number }
  | { Stolen: number }
  | { Special: number }
  | { Route: { visible: number; path: MovePath } }
  /** `selected` is a decimal string above `Number.MAX_SAFE_INTEGER`. */
  | { Cargo: { group: number; selected: number | string } };

export type EntityChange =
  | { type: "moved"; from: Placement; to: Placement }
  | { type: "tapped"; tapped: boolean }
  | { type: "controller"; controller: Player }
  | { type: "carried_by"; carrier: number | null }
  | { type: "transformed"; from: Card; to: Card }
  | { type: "deaths_door"; active: boolean };

export type ValueTarget = { player: Player } | { entity: EntityRef };
export type ValueKind = "life" | "mana" | "damage" | { threshold: Element };
export type EndReason = "victory" | "deck_out" | "rules_draw" | "concede";

export type Event =
  | { revision: number; type: "phase"; turn: number; active: Player; phase: unknown }
  | {
      revision: number;
      type: "zone_move";
      owner: Player;
      card: Card | null;
      entity?: EntityRef;
      from: Zone;
      to: Zone;
    }
  | { revision: number; type: "entity_update"; entity: EntityRef; change: EntityChange }
  | {
      revision: number;
      type: "value_delta";
      target: ValueTarget;
      kind: ValueKind;
      delta: number;
      value: number;
    }
  | { revision: number; type: "outcome"; winner: Player | null; reason: EndReason };

/** Trusted host data. Only events are redacted for public spectators. */
export interface Receipt {
  revision: number;
  viewer: Player;
  seat: Player;
  choice: Choice;
  action: { variant: string; fields?: Record<string, unknown> } | null;
  events: Event[];
}
