import 'package:material_ui/material_ui.dart';

import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// What still has to happen before a new account can sign in, a sentence each.
/// As dashboard/src/joining.ts: change them together.
List<String> whatNext(Waits waits, String email) => [
  if (waits.confirm) 'We sent a link to $email. Open it within 24 hours to confirm the address.',
  if (waits.approval) ...[
    '${waits.confirm ? 'Then whoever' : 'Whoever'} runs this relay has to approve your account.',
    waits.confirm ? 'You\'ll get an email when they have.' : 'Sign in later to see whether they have.',
  ],
  'If you already had an account with this address, nothing changed: sign in instead.',
];

/// What those who run the relay see, for whoever joins it or is [adding] a
/// machine: what they're shown, and what they aren't.
({List<String> shown, String rest}) operatorsSee(OperatorsSee sees, {bool adding = false}) {
  final shown = [
    if (!adding) 'Your email address, and when and from where you sign in',
    if (sees.machines)
      adding ? 'This machine\'s name, and when it\'s online' : 'The names of your machines, and which are online'
    else if (!adding)
      'How many machines you have',
    if (sees.actions) 'What\'s done on ${adding ? 'it' : 'your machines'}: who, when and from where',
  ];
  final hidden = [
    if (!sees.machines) adding ? 'this machine\'s name' : 'your machines\' names',
    if (!sees.actions) 'what\'s done on ${adding ? 'it' : 'them'}',
  ].join(' or ');
  final courtesy = hidden.isEmpty ? '' : 'They aren\'t shown $hidden, but whoever has the server could find out. ';
  return (
    shown: shown,
    rest: '${courtesy}Nobody there can see what\'s on your screens, in your files or what you type.',
  );
}

class OperatorsSeeNote extends StatelessWidget {
  const OperatorsSeeNote(this.sees, {super.key, this.adding = false});

  final OperatorsSee sees;
  final bool adding;

  @override
  Widget build(BuildContext context) {
    final (:shown, :rest) = operatorsSee(sees, adding: adding);
    final small = Theme.of(context).textTheme.bodySmall?.copyWith(color: Hawk.fg2);
    return Container(
      padding: const EdgeInsets.only(top: 12),
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 6,
        children: [
          const Label('What those who run this relay see'),
          for (final what in shown)
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 8,
              children: [
                Text('•', style: small),
                Expanded(child: Text(what, style: small)),
              ],
            ),
          Text(rest, style: small),
        ],
      ),
    );
  }
}
