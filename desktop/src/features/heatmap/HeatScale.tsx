import type { Copy } from "../../app/i18n";

export function HeatScale({ copy }: { copy: Copy }) {
  return <div className="heat-scale">
    <span>{copy.heatLess}</span>
    {[0, 1, 2, 3, 4].map((level) => <i key={level} aria-hidden="true" className={`hm-l${level}`} />)}
    <span>{copy.heatMore}</span>
  </div>;
}
