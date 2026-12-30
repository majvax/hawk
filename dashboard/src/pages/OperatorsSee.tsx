import { type JSX, useEffect, useState } from "react";

import { getJoining } from "../api.js";
import { type OperatorsSee, operatorsSee } from "../joining.js";

// What those who run the relay see, for whoever is about to give it something.
export function OperatorsSeeNote({ sees, adding = false }: { sees: OperatorsSee; adding?: boolean }): JSX.Element {
  const { shown, rest } = operatorsSee(sees, adding);
  return (
    <div className="operators-see">
      <span className="label">What those who run this relay see</span>
      {shown.length > 0 && (
        <ul>
          {shown.map((what) => (
            <li key={what}>{what}</li>
          ))}
        </ul>
      )}
      <p>{rest}</p>
    </div>
  );
}

// The same for a machine that's being added. Nothing until the relay says.
export function OperatorsSeeMachine(): JSX.Element | null {
  const [sees, setSees] = useState<OperatorsSee | null>(null);
  useEffect(() => {
    getJoining().then(
      (joining) => setSees(joining.operators),
      () => {},
    );
  }, []);
  return sees === null ? null : <OperatorsSeeNote sees={sees} adding />;
}
