// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'api.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$AppEvent {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'AppEvent()';
}


}

/// @nodoc
class $AppEventCopyWith<$Res>  {
$AppEventCopyWith(AppEvent _, $Res Function(AppEvent) __);
}


/// Adds pattern-matching-related methods to [AppEvent].
extension AppEventPatterns on AppEvent {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( AppEvent_Machines value)?  machines,TResult Function( AppEvent_Watching value)?  watching,TResult Function( AppEvent_Elevated value)?  elevated,TResult Function( AppEvent_VideoSize value)?  videoSize,TResult Function( AppEvent_Displays value)?  displays,TResult Function( AppEvent_Quality value)?  quality,TResult Function( AppEvent_Sas value)?  sas,TResult Function( AppEvent_Outputs value)?  outputs,TResult Function( AppEvent_Metrics value)?  metrics,TResult Function( AppEvent_NumbersReady value)?  numbersReady,TResult Function( AppEvent_Numbers value)?  numbers,TResult Function( AppEvent_NoNumbers value)?  noNumbers,TResult Function( AppEvent_Config value)?  config,TResult Function( AppEvent_ProcessEnded value)?  processEnded,TResult Function( AppEvent_Stats value)?  stats,TResult Function( AppEvent_Shell value)?  shell,TResult Function( AppEvent_SignedIn value)?  signedIn,TResult Function( AppEvent_Files value)?  files,TResult Function( AppEvent_Clipboard value)?  clipboard,TResult Function( AppEvent_Picture value)?  picture,TResult Function( AppEvent_PictureComing value)?  pictureComing,TResult Function( AppEvent_PictureTooLarge value)?  pictureTooLarge,TResult Function( AppEvent_PicturePasted value)?  picturePasted,TResult Function( AppEvent_VideoFailed value)?  videoFailed,TResult Function( AppEvent_SoundFailed value)?  soundFailed,TResult Function( AppEvent_Offline value)?  offline,TResult Function( AppEvent_Refused value)?  refused,TResult Function( AppEvent_Connected value)?  connected,TResult Function( AppEvent_Reconnecting value)?  reconnecting,TResult Function( AppEvent_OwnerSeen value)?  ownerSeen,TResult Function( AppEvent_ListSeen value)?  listSeen,TResult Function( AppEvent_SignedOut value)?  signedOut,required TResult orElse(),}){
final _that = this;
switch (_that) {
case AppEvent_Machines() when machines != null:
return machines(_that);case AppEvent_Watching() when watching != null:
return watching(_that);case AppEvent_Elevated() when elevated != null:
return elevated(_that);case AppEvent_VideoSize() when videoSize != null:
return videoSize(_that);case AppEvent_Displays() when displays != null:
return displays(_that);case AppEvent_Quality() when quality != null:
return quality(_that);case AppEvent_Sas() when sas != null:
return sas(_that);case AppEvent_Outputs() when outputs != null:
return outputs(_that);case AppEvent_Metrics() when metrics != null:
return metrics(_that);case AppEvent_NumbersReady() when numbersReady != null:
return numbersReady(_that);case AppEvent_Numbers() when numbers != null:
return numbers(_that);case AppEvent_NoNumbers() when noNumbers != null:
return noNumbers(_that);case AppEvent_Config() when config != null:
return config(_that);case AppEvent_ProcessEnded() when processEnded != null:
return processEnded(_that);case AppEvent_Stats() when stats != null:
return stats(_that);case AppEvent_Shell() when shell != null:
return shell(_that);case AppEvent_SignedIn() when signedIn != null:
return signedIn(_that);case AppEvent_Files() when files != null:
return files(_that);case AppEvent_Clipboard() when clipboard != null:
return clipboard(_that);case AppEvent_Picture() when picture != null:
return picture(_that);case AppEvent_PictureComing() when pictureComing != null:
return pictureComing(_that);case AppEvent_PictureTooLarge() when pictureTooLarge != null:
return pictureTooLarge(_that);case AppEvent_PicturePasted() when picturePasted != null:
return picturePasted(_that);case AppEvent_VideoFailed() when videoFailed != null:
return videoFailed(_that);case AppEvent_SoundFailed() when soundFailed != null:
return soundFailed(_that);case AppEvent_Offline() when offline != null:
return offline(_that);case AppEvent_Refused() when refused != null:
return refused(_that);case AppEvent_Connected() when connected != null:
return connected(_that);case AppEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that);case AppEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that);case AppEvent_ListSeen() when listSeen != null:
return listSeen(_that);case AppEvent_SignedOut() when signedOut != null:
return signedOut(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( AppEvent_Machines value)  machines,required TResult Function( AppEvent_Watching value)  watching,required TResult Function( AppEvent_Elevated value)  elevated,required TResult Function( AppEvent_VideoSize value)  videoSize,required TResult Function( AppEvent_Displays value)  displays,required TResult Function( AppEvent_Quality value)  quality,required TResult Function( AppEvent_Sas value)  sas,required TResult Function( AppEvent_Outputs value)  outputs,required TResult Function( AppEvent_Metrics value)  metrics,required TResult Function( AppEvent_NumbersReady value)  numbersReady,required TResult Function( AppEvent_Numbers value)  numbers,required TResult Function( AppEvent_NoNumbers value)  noNumbers,required TResult Function( AppEvent_Config value)  config,required TResult Function( AppEvent_ProcessEnded value)  processEnded,required TResult Function( AppEvent_Stats value)  stats,required TResult Function( AppEvent_Shell value)  shell,required TResult Function( AppEvent_SignedIn value)  signedIn,required TResult Function( AppEvent_Files value)  files,required TResult Function( AppEvent_Clipboard value)  clipboard,required TResult Function( AppEvent_Picture value)  picture,required TResult Function( AppEvent_PictureComing value)  pictureComing,required TResult Function( AppEvent_PictureTooLarge value)  pictureTooLarge,required TResult Function( AppEvent_PicturePasted value)  picturePasted,required TResult Function( AppEvent_VideoFailed value)  videoFailed,required TResult Function( AppEvent_SoundFailed value)  soundFailed,required TResult Function( AppEvent_Offline value)  offline,required TResult Function( AppEvent_Refused value)  refused,required TResult Function( AppEvent_Connected value)  connected,required TResult Function( AppEvent_Reconnecting value)  reconnecting,required TResult Function( AppEvent_OwnerSeen value)  ownerSeen,required TResult Function( AppEvent_ListSeen value)  listSeen,required TResult Function( AppEvent_SignedOut value)  signedOut,}){
final _that = this;
switch (_that) {
case AppEvent_Machines():
return machines(_that);case AppEvent_Watching():
return watching(_that);case AppEvent_Elevated():
return elevated(_that);case AppEvent_VideoSize():
return videoSize(_that);case AppEvent_Displays():
return displays(_that);case AppEvent_Quality():
return quality(_that);case AppEvent_Sas():
return sas(_that);case AppEvent_Outputs():
return outputs(_that);case AppEvent_Metrics():
return metrics(_that);case AppEvent_NumbersReady():
return numbersReady(_that);case AppEvent_Numbers():
return numbers(_that);case AppEvent_NoNumbers():
return noNumbers(_that);case AppEvent_Config():
return config(_that);case AppEvent_ProcessEnded():
return processEnded(_that);case AppEvent_Stats():
return stats(_that);case AppEvent_Shell():
return shell(_that);case AppEvent_SignedIn():
return signedIn(_that);case AppEvent_Files():
return files(_that);case AppEvent_Clipboard():
return clipboard(_that);case AppEvent_Picture():
return picture(_that);case AppEvent_PictureComing():
return pictureComing(_that);case AppEvent_PictureTooLarge():
return pictureTooLarge(_that);case AppEvent_PicturePasted():
return picturePasted(_that);case AppEvent_VideoFailed():
return videoFailed(_that);case AppEvent_SoundFailed():
return soundFailed(_that);case AppEvent_Offline():
return offline(_that);case AppEvent_Refused():
return refused(_that);case AppEvent_Connected():
return connected(_that);case AppEvent_Reconnecting():
return reconnecting(_that);case AppEvent_OwnerSeen():
return ownerSeen(_that);case AppEvent_ListSeen():
return listSeen(_that);case AppEvent_SignedOut():
return signedOut(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( AppEvent_Machines value)?  machines,TResult? Function( AppEvent_Watching value)?  watching,TResult? Function( AppEvent_Elevated value)?  elevated,TResult? Function( AppEvent_VideoSize value)?  videoSize,TResult? Function( AppEvent_Displays value)?  displays,TResult? Function( AppEvent_Quality value)?  quality,TResult? Function( AppEvent_Sas value)?  sas,TResult? Function( AppEvent_Outputs value)?  outputs,TResult? Function( AppEvent_Metrics value)?  metrics,TResult? Function( AppEvent_NumbersReady value)?  numbersReady,TResult? Function( AppEvent_Numbers value)?  numbers,TResult? Function( AppEvent_NoNumbers value)?  noNumbers,TResult? Function( AppEvent_Config value)?  config,TResult? Function( AppEvent_ProcessEnded value)?  processEnded,TResult? Function( AppEvent_Stats value)?  stats,TResult? Function( AppEvent_Shell value)?  shell,TResult? Function( AppEvent_SignedIn value)?  signedIn,TResult? Function( AppEvent_Files value)?  files,TResult? Function( AppEvent_Clipboard value)?  clipboard,TResult? Function( AppEvent_Picture value)?  picture,TResult? Function( AppEvent_PictureComing value)?  pictureComing,TResult? Function( AppEvent_PictureTooLarge value)?  pictureTooLarge,TResult? Function( AppEvent_PicturePasted value)?  picturePasted,TResult? Function( AppEvent_VideoFailed value)?  videoFailed,TResult? Function( AppEvent_SoundFailed value)?  soundFailed,TResult? Function( AppEvent_Offline value)?  offline,TResult? Function( AppEvent_Refused value)?  refused,TResult? Function( AppEvent_Connected value)?  connected,TResult? Function( AppEvent_Reconnecting value)?  reconnecting,TResult? Function( AppEvent_OwnerSeen value)?  ownerSeen,TResult? Function( AppEvent_ListSeen value)?  listSeen,TResult? Function( AppEvent_SignedOut value)?  signedOut,}){
final _that = this;
switch (_that) {
case AppEvent_Machines() when machines != null:
return machines(_that);case AppEvent_Watching() when watching != null:
return watching(_that);case AppEvent_Elevated() when elevated != null:
return elevated(_that);case AppEvent_VideoSize() when videoSize != null:
return videoSize(_that);case AppEvent_Displays() when displays != null:
return displays(_that);case AppEvent_Quality() when quality != null:
return quality(_that);case AppEvent_Sas() when sas != null:
return sas(_that);case AppEvent_Outputs() when outputs != null:
return outputs(_that);case AppEvent_Metrics() when metrics != null:
return metrics(_that);case AppEvent_NumbersReady() when numbersReady != null:
return numbersReady(_that);case AppEvent_Numbers() when numbers != null:
return numbers(_that);case AppEvent_NoNumbers() when noNumbers != null:
return noNumbers(_that);case AppEvent_Config() when config != null:
return config(_that);case AppEvent_ProcessEnded() when processEnded != null:
return processEnded(_that);case AppEvent_Stats() when stats != null:
return stats(_that);case AppEvent_Shell() when shell != null:
return shell(_that);case AppEvent_SignedIn() when signedIn != null:
return signedIn(_that);case AppEvent_Files() when files != null:
return files(_that);case AppEvent_Clipboard() when clipboard != null:
return clipboard(_that);case AppEvent_Picture() when picture != null:
return picture(_that);case AppEvent_PictureComing() when pictureComing != null:
return pictureComing(_that);case AppEvent_PictureTooLarge() when pictureTooLarge != null:
return pictureTooLarge(_that);case AppEvent_PicturePasted() when picturePasted != null:
return picturePasted(_that);case AppEvent_VideoFailed() when videoFailed != null:
return videoFailed(_that);case AppEvent_SoundFailed() when soundFailed != null:
return soundFailed(_that);case AppEvent_Offline() when offline != null:
return offline(_that);case AppEvent_Refused() when refused != null:
return refused(_that);case AppEvent_Connected() when connected != null:
return connected(_that);case AppEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that);case AppEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that);case AppEvent_ListSeen() when listSeen != null:
return listSeen(_that);case AppEvent_SignedOut() when signedOut != null:
return signedOut(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( List<Machine> machines)?  machines,TResult Function( List<String> permissions,  bool shell,  bool clipboard,  bool pictures,  bool files,  bool metrics)?  watching,TResult Function( bool elevated)?  elevated,TResult Function( int width,  int height)?  videoSize,TResult Function( List<PcDisplay> displays,  String current)?  displays,TResult Function( String preset,  int bitrate,  int fps)?  quality,TResult Function( String? failure)?  sas,TResult Function( List<SoundOutput> outputs,  String selected,  bool sound,  String error)?  outputs,TResult Function( int op,  String data)?  metrics,TResult Function( String machine)?  numbersReady,TResult Function( String machine,  int op,  String data)?  numbers,TResult Function( String machine,  String? reason)?  noNumbers,TResult Function( String config)?  config,TResult Function( PlatformInt64 pid,  String name,  String? failure)?  processEnded,TResult Function( Stats stats)?  stats,TResult Function( int op,  String header,  Uint8List data)?  shell,TResult Function( String id,  String account,  String? problem)?  signedIn,TResult Function( FilesNow files)?  files,TResult Function( String text,  bool pushed)?  clipboard,TResult Function( Uint8List png,  bool pushed)?  picture,TResult Function()?  pictureComing,TResult Function( bool pushed)?  pictureTooLarge,TResult Function( String? failure)?  picturePasted,TResult Function( String reason)?  videoFailed,TResult Function( String reason)?  soundFailed,TResult Function()?  offline,TResult Function( String reason)?  refused,TResult Function()?  connected,TResult Function( String reason)?  reconnecting,TResult Function( String email,  String key)?  ownerSeen,TResult Function( String fleet,  PlatformInt64 number)?  listSeen,TResult Function( String reason,  bool over)?  signedOut,required TResult orElse(),}) {final _that = this;
switch (_that) {
case AppEvent_Machines() when machines != null:
return machines(_that.machines);case AppEvent_Watching() when watching != null:
return watching(_that.permissions,_that.shell,_that.clipboard,_that.pictures,_that.files,_that.metrics);case AppEvent_Elevated() when elevated != null:
return elevated(_that.elevated);case AppEvent_VideoSize() when videoSize != null:
return videoSize(_that.width,_that.height);case AppEvent_Displays() when displays != null:
return displays(_that.displays,_that.current);case AppEvent_Quality() when quality != null:
return quality(_that.preset,_that.bitrate,_that.fps);case AppEvent_Sas() when sas != null:
return sas(_that.failure);case AppEvent_Outputs() when outputs != null:
return outputs(_that.outputs,_that.selected,_that.sound,_that.error);case AppEvent_Metrics() when metrics != null:
return metrics(_that.op,_that.data);case AppEvent_NumbersReady() when numbersReady != null:
return numbersReady(_that.machine);case AppEvent_Numbers() when numbers != null:
return numbers(_that.machine,_that.op,_that.data);case AppEvent_NoNumbers() when noNumbers != null:
return noNumbers(_that.machine,_that.reason);case AppEvent_Config() when config != null:
return config(_that.config);case AppEvent_ProcessEnded() when processEnded != null:
return processEnded(_that.pid,_that.name,_that.failure);case AppEvent_Stats() when stats != null:
return stats(_that.stats);case AppEvent_Shell() when shell != null:
return shell(_that.op,_that.header,_that.data);case AppEvent_SignedIn() when signedIn != null:
return signedIn(_that.id,_that.account,_that.problem);case AppEvent_Files() when files != null:
return files(_that.files);case AppEvent_Clipboard() when clipboard != null:
return clipboard(_that.text,_that.pushed);case AppEvent_Picture() when picture != null:
return picture(_that.png,_that.pushed);case AppEvent_PictureComing() when pictureComing != null:
return pictureComing();case AppEvent_PictureTooLarge() when pictureTooLarge != null:
return pictureTooLarge(_that.pushed);case AppEvent_PicturePasted() when picturePasted != null:
return picturePasted(_that.failure);case AppEvent_VideoFailed() when videoFailed != null:
return videoFailed(_that.reason);case AppEvent_SoundFailed() when soundFailed != null:
return soundFailed(_that.reason);case AppEvent_Offline() when offline != null:
return offline();case AppEvent_Refused() when refused != null:
return refused(_that.reason);case AppEvent_Connected() when connected != null:
return connected();case AppEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case AppEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that.email,_that.key);case AppEvent_ListSeen() when listSeen != null:
return listSeen(_that.fleet,_that.number);case AppEvent_SignedOut() when signedOut != null:
return signedOut(_that.reason,_that.over);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( List<Machine> machines)  machines,required TResult Function( List<String> permissions,  bool shell,  bool clipboard,  bool pictures,  bool files,  bool metrics)  watching,required TResult Function( bool elevated)  elevated,required TResult Function( int width,  int height)  videoSize,required TResult Function( List<PcDisplay> displays,  String current)  displays,required TResult Function( String preset,  int bitrate,  int fps)  quality,required TResult Function( String? failure)  sas,required TResult Function( List<SoundOutput> outputs,  String selected,  bool sound,  String error)  outputs,required TResult Function( int op,  String data)  metrics,required TResult Function( String machine)  numbersReady,required TResult Function( String machine,  int op,  String data)  numbers,required TResult Function( String machine,  String? reason)  noNumbers,required TResult Function( String config)  config,required TResult Function( PlatformInt64 pid,  String name,  String? failure)  processEnded,required TResult Function( Stats stats)  stats,required TResult Function( int op,  String header,  Uint8List data)  shell,required TResult Function( String id,  String account,  String? problem)  signedIn,required TResult Function( FilesNow files)  files,required TResult Function( String text,  bool pushed)  clipboard,required TResult Function( Uint8List png,  bool pushed)  picture,required TResult Function()  pictureComing,required TResult Function( bool pushed)  pictureTooLarge,required TResult Function( String? failure)  picturePasted,required TResult Function( String reason)  videoFailed,required TResult Function( String reason)  soundFailed,required TResult Function()  offline,required TResult Function( String reason)  refused,required TResult Function()  connected,required TResult Function( String reason)  reconnecting,required TResult Function( String email,  String key)  ownerSeen,required TResult Function( String fleet,  PlatformInt64 number)  listSeen,required TResult Function( String reason,  bool over)  signedOut,}) {final _that = this;
switch (_that) {
case AppEvent_Machines():
return machines(_that.machines);case AppEvent_Watching():
return watching(_that.permissions,_that.shell,_that.clipboard,_that.pictures,_that.files,_that.metrics);case AppEvent_Elevated():
return elevated(_that.elevated);case AppEvent_VideoSize():
return videoSize(_that.width,_that.height);case AppEvent_Displays():
return displays(_that.displays,_that.current);case AppEvent_Quality():
return quality(_that.preset,_that.bitrate,_that.fps);case AppEvent_Sas():
return sas(_that.failure);case AppEvent_Outputs():
return outputs(_that.outputs,_that.selected,_that.sound,_that.error);case AppEvent_Metrics():
return metrics(_that.op,_that.data);case AppEvent_NumbersReady():
return numbersReady(_that.machine);case AppEvent_Numbers():
return numbers(_that.machine,_that.op,_that.data);case AppEvent_NoNumbers():
return noNumbers(_that.machine,_that.reason);case AppEvent_Config():
return config(_that.config);case AppEvent_ProcessEnded():
return processEnded(_that.pid,_that.name,_that.failure);case AppEvent_Stats():
return stats(_that.stats);case AppEvent_Shell():
return shell(_that.op,_that.header,_that.data);case AppEvent_SignedIn():
return signedIn(_that.id,_that.account,_that.problem);case AppEvent_Files():
return files(_that.files);case AppEvent_Clipboard():
return clipboard(_that.text,_that.pushed);case AppEvent_Picture():
return picture(_that.png,_that.pushed);case AppEvent_PictureComing():
return pictureComing();case AppEvent_PictureTooLarge():
return pictureTooLarge(_that.pushed);case AppEvent_PicturePasted():
return picturePasted(_that.failure);case AppEvent_VideoFailed():
return videoFailed(_that.reason);case AppEvent_SoundFailed():
return soundFailed(_that.reason);case AppEvent_Offline():
return offline();case AppEvent_Refused():
return refused(_that.reason);case AppEvent_Connected():
return connected();case AppEvent_Reconnecting():
return reconnecting(_that.reason);case AppEvent_OwnerSeen():
return ownerSeen(_that.email,_that.key);case AppEvent_ListSeen():
return listSeen(_that.fleet,_that.number);case AppEvent_SignedOut():
return signedOut(_that.reason,_that.over);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( List<Machine> machines)?  machines,TResult? Function( List<String> permissions,  bool shell,  bool clipboard,  bool pictures,  bool files,  bool metrics)?  watching,TResult? Function( bool elevated)?  elevated,TResult? Function( int width,  int height)?  videoSize,TResult? Function( List<PcDisplay> displays,  String current)?  displays,TResult? Function( String preset,  int bitrate,  int fps)?  quality,TResult? Function( String? failure)?  sas,TResult? Function( List<SoundOutput> outputs,  String selected,  bool sound,  String error)?  outputs,TResult? Function( int op,  String data)?  metrics,TResult? Function( String machine)?  numbersReady,TResult? Function( String machine,  int op,  String data)?  numbers,TResult? Function( String machine,  String? reason)?  noNumbers,TResult? Function( String config)?  config,TResult? Function( PlatformInt64 pid,  String name,  String? failure)?  processEnded,TResult? Function( Stats stats)?  stats,TResult? Function( int op,  String header,  Uint8List data)?  shell,TResult? Function( String id,  String account,  String? problem)?  signedIn,TResult? Function( FilesNow files)?  files,TResult? Function( String text,  bool pushed)?  clipboard,TResult? Function( Uint8List png,  bool pushed)?  picture,TResult? Function()?  pictureComing,TResult? Function( bool pushed)?  pictureTooLarge,TResult? Function( String? failure)?  picturePasted,TResult? Function( String reason)?  videoFailed,TResult? Function( String reason)?  soundFailed,TResult? Function()?  offline,TResult? Function( String reason)?  refused,TResult? Function()?  connected,TResult? Function( String reason)?  reconnecting,TResult? Function( String email,  String key)?  ownerSeen,TResult? Function( String fleet,  PlatformInt64 number)?  listSeen,TResult? Function( String reason,  bool over)?  signedOut,}) {final _that = this;
switch (_that) {
case AppEvent_Machines() when machines != null:
return machines(_that.machines);case AppEvent_Watching() when watching != null:
return watching(_that.permissions,_that.shell,_that.clipboard,_that.pictures,_that.files,_that.metrics);case AppEvent_Elevated() when elevated != null:
return elevated(_that.elevated);case AppEvent_VideoSize() when videoSize != null:
return videoSize(_that.width,_that.height);case AppEvent_Displays() when displays != null:
return displays(_that.displays,_that.current);case AppEvent_Quality() when quality != null:
return quality(_that.preset,_that.bitrate,_that.fps);case AppEvent_Sas() when sas != null:
return sas(_that.failure);case AppEvent_Outputs() when outputs != null:
return outputs(_that.outputs,_that.selected,_that.sound,_that.error);case AppEvent_Metrics() when metrics != null:
return metrics(_that.op,_that.data);case AppEvent_NumbersReady() when numbersReady != null:
return numbersReady(_that.machine);case AppEvent_Numbers() when numbers != null:
return numbers(_that.machine,_that.op,_that.data);case AppEvent_NoNumbers() when noNumbers != null:
return noNumbers(_that.machine,_that.reason);case AppEvent_Config() when config != null:
return config(_that.config);case AppEvent_ProcessEnded() when processEnded != null:
return processEnded(_that.pid,_that.name,_that.failure);case AppEvent_Stats() when stats != null:
return stats(_that.stats);case AppEvent_Shell() when shell != null:
return shell(_that.op,_that.header,_that.data);case AppEvent_SignedIn() when signedIn != null:
return signedIn(_that.id,_that.account,_that.problem);case AppEvent_Files() when files != null:
return files(_that.files);case AppEvent_Clipboard() when clipboard != null:
return clipboard(_that.text,_that.pushed);case AppEvent_Picture() when picture != null:
return picture(_that.png,_that.pushed);case AppEvent_PictureComing() when pictureComing != null:
return pictureComing();case AppEvent_PictureTooLarge() when pictureTooLarge != null:
return pictureTooLarge(_that.pushed);case AppEvent_PicturePasted() when picturePasted != null:
return picturePasted(_that.failure);case AppEvent_VideoFailed() when videoFailed != null:
return videoFailed(_that.reason);case AppEvent_SoundFailed() when soundFailed != null:
return soundFailed(_that.reason);case AppEvent_Offline() when offline != null:
return offline();case AppEvent_Refused() when refused != null:
return refused(_that.reason);case AppEvent_Connected() when connected != null:
return connected();case AppEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that.reason);case AppEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that.email,_that.key);case AppEvent_ListSeen() when listSeen != null:
return listSeen(_that.fleet,_that.number);case AppEvent_SignedOut() when signedOut != null:
return signedOut(_that.reason,_that.over);case _:
  return null;

}
}

}

/// @nodoc


class AppEvent_Machines extends AppEvent {
  const AppEvent_Machines({required  List<Machine> machines}): _machines = machines,super._();
  

 final  List<Machine> _machines;
 List<Machine> get machines {
  if (_machines is EqualUnmodifiableListView) return _machines;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_machines);
}


/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_MachinesCopyWith<AppEvent_Machines> get copyWith => _$AppEvent_MachinesCopyWithImpl<AppEvent_Machines>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Machines&&const DeepCollectionEquality().equals(other.machines, _machines));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_machines));
}

@override
String toString() {
    return 'AppEvent.machines(machines: $machines)';
}


}

/// @nodoc
abstract mixin class $AppEvent_MachinesCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_MachinesCopyWith(AppEvent_Machines value, $Res Function(AppEvent_Machines) _then) = _$AppEvent_MachinesCopyWithImpl;
@useResult
$Res call({
 List<Machine> machines
});




}
/// @nodoc
class _$AppEvent_MachinesCopyWithImpl<$Res>
    implements $AppEvent_MachinesCopyWith<$Res> {
  _$AppEvent_MachinesCopyWithImpl(this._self, this._then);

  final AppEvent_Machines _self;
  final $Res Function(AppEvent_Machines) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machines = null,}) {
  return _then(AppEvent_Machines(
machines: null == machines ? _self._machines : machines // ignore: cast_nullable_to_non_nullable
as List<Machine>,
  ));
}


}

/// @nodoc


class AppEvent_Watching extends AppEvent {
  const AppEvent_Watching({required  List<String> permissions, required this.shell, required this.clipboard, required this.pictures, required this.files, required this.metrics}): _permissions = permissions,super._();
  

 final  List<String> _permissions;
 List<String> get permissions {
  if (_permissions is EqualUnmodifiableListView) return _permissions;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_permissions);
}

 final  bool shell;
 final  bool clipboard;
 final  bool pictures;
 final  bool files;
 final  bool metrics;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_WatchingCopyWith<AppEvent_Watching> get copyWith => _$AppEvent_WatchingCopyWithImpl<AppEvent_Watching>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Watching&&const DeepCollectionEquality().equals(other.permissions, _permissions)&&(identical(other.shell, shell) || other.shell == shell)&&(identical(other.clipboard, clipboard) || other.clipboard == clipboard)&&(identical(other.pictures, pictures) || other.pictures == pictures)&&(identical(other.files, files) || other.files == files)&&(identical(other.metrics, metrics) || other.metrics == metrics));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_permissions),shell,clipboard,pictures,files,metrics);
}

@override
String toString() {
    return 'AppEvent.watching(permissions: $permissions, shell: $shell, clipboard: $clipboard, pictures: $pictures, files: $files, metrics: $metrics)';
}


}

/// @nodoc
abstract mixin class $AppEvent_WatchingCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_WatchingCopyWith(AppEvent_Watching value, $Res Function(AppEvent_Watching) _then) = _$AppEvent_WatchingCopyWithImpl;
@useResult
$Res call({
 List<String> permissions, bool shell, bool clipboard, bool pictures, bool files, bool metrics
});




}
/// @nodoc
class _$AppEvent_WatchingCopyWithImpl<$Res>
    implements $AppEvent_WatchingCopyWith<$Res> {
  _$AppEvent_WatchingCopyWithImpl(this._self, this._then);

  final AppEvent_Watching _self;
  final $Res Function(AppEvent_Watching) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? permissions = null,Object? shell = null,Object? clipboard = null,Object? pictures = null,Object? files = null,Object? metrics = null,}) {
  return _then(AppEvent_Watching(
permissions: null == permissions ? _self._permissions : permissions // ignore: cast_nullable_to_non_nullable
as List<String>,shell: null == shell ? _self.shell : shell // ignore: cast_nullable_to_non_nullable
as bool,clipboard: null == clipboard ? _self.clipboard : clipboard // ignore: cast_nullable_to_non_nullable
as bool,pictures: null == pictures ? _self.pictures : pictures // ignore: cast_nullable_to_non_nullable
as bool,files: null == files ? _self.files : files // ignore: cast_nullable_to_non_nullable
as bool,metrics: null == metrics ? _self.metrics : metrics // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class AppEvent_Elevated extends AppEvent {
  const AppEvent_Elevated({required this.elevated}): super._();
  

 final  bool elevated;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ElevatedCopyWith<AppEvent_Elevated> get copyWith => _$AppEvent_ElevatedCopyWithImpl<AppEvent_Elevated>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Elevated&&(identical(other.elevated, elevated) || other.elevated == elevated));
}


@override
int get hashCode {
    return Object.hash(runtimeType,elevated);
}

@override
String toString() {
    return 'AppEvent.elevated(elevated: $elevated)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ElevatedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ElevatedCopyWith(AppEvent_Elevated value, $Res Function(AppEvent_Elevated) _then) = _$AppEvent_ElevatedCopyWithImpl;
@useResult
$Res call({
 bool elevated
});




}
/// @nodoc
class _$AppEvent_ElevatedCopyWithImpl<$Res>
    implements $AppEvent_ElevatedCopyWith<$Res> {
  _$AppEvent_ElevatedCopyWithImpl(this._self, this._then);

  final AppEvent_Elevated _self;
  final $Res Function(AppEvent_Elevated) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? elevated = null,}) {
  return _then(AppEvent_Elevated(
elevated: null == elevated ? _self.elevated : elevated // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class AppEvent_VideoSize extends AppEvent {
  const AppEvent_VideoSize({required this.width, required this.height}): super._();
  

 final  int width;
 final  int height;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_VideoSizeCopyWith<AppEvent_VideoSize> get copyWith => _$AppEvent_VideoSizeCopyWithImpl<AppEvent_VideoSize>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_VideoSize&&(identical(other.width, width) || other.width == width)&&(identical(other.height, height) || other.height == height));
}


@override
int get hashCode {
    return Object.hash(runtimeType,width,height);
}

@override
String toString() {
    return 'AppEvent.videoSize(width: $width, height: $height)';
}


}

/// @nodoc
abstract mixin class $AppEvent_VideoSizeCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_VideoSizeCopyWith(AppEvent_VideoSize value, $Res Function(AppEvent_VideoSize) _then) = _$AppEvent_VideoSizeCopyWithImpl;
@useResult
$Res call({
 int width, int height
});




}
/// @nodoc
class _$AppEvent_VideoSizeCopyWithImpl<$Res>
    implements $AppEvent_VideoSizeCopyWith<$Res> {
  _$AppEvent_VideoSizeCopyWithImpl(this._self, this._then);

  final AppEvent_VideoSize _self;
  final $Res Function(AppEvent_VideoSize) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? width = null,Object? height = null,}) {
  return _then(AppEvent_VideoSize(
width: null == width ? _self.width : width // ignore: cast_nullable_to_non_nullable
as int,height: null == height ? _self.height : height // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class AppEvent_Displays extends AppEvent {
  const AppEvent_Displays({required  List<PcDisplay> displays, required this.current}): _displays = displays,super._();
  

 final  List<PcDisplay> _displays;
 List<PcDisplay> get displays {
  if (_displays is EqualUnmodifiableListView) return _displays;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_displays);
}

 final  String current;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_DisplaysCopyWith<AppEvent_Displays> get copyWith => _$AppEvent_DisplaysCopyWithImpl<AppEvent_Displays>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Displays&&const DeepCollectionEquality().equals(other.displays, _displays)&&(identical(other.current, current) || other.current == current));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_displays),current);
}

@override
String toString() {
    return 'AppEvent.displays(displays: $displays, current: $current)';
}


}

/// @nodoc
abstract mixin class $AppEvent_DisplaysCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_DisplaysCopyWith(AppEvent_Displays value, $Res Function(AppEvent_Displays) _then) = _$AppEvent_DisplaysCopyWithImpl;
@useResult
$Res call({
 List<PcDisplay> displays, String current
});




}
/// @nodoc
class _$AppEvent_DisplaysCopyWithImpl<$Res>
    implements $AppEvent_DisplaysCopyWith<$Res> {
  _$AppEvent_DisplaysCopyWithImpl(this._self, this._then);

  final AppEvent_Displays _self;
  final $Res Function(AppEvent_Displays) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? displays = null,Object? current = null,}) {
  return _then(AppEvent_Displays(
displays: null == displays ? _self._displays : displays // ignore: cast_nullable_to_non_nullable
as List<PcDisplay>,current: null == current ? _self.current : current // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_Quality extends AppEvent {
  const AppEvent_Quality({required this.preset, required this.bitrate, required this.fps}): super._();
  

 final  String preset;
 final  int bitrate;
 final  int fps;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_QualityCopyWith<AppEvent_Quality> get copyWith => _$AppEvent_QualityCopyWithImpl<AppEvent_Quality>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Quality&&(identical(other.preset, preset) || other.preset == preset)&&(identical(other.bitrate, bitrate) || other.bitrate == bitrate)&&(identical(other.fps, fps) || other.fps == fps));
}


@override
int get hashCode {
    return Object.hash(runtimeType,preset,bitrate,fps);
}

@override
String toString() {
    return 'AppEvent.quality(preset: $preset, bitrate: $bitrate, fps: $fps)';
}


}

/// @nodoc
abstract mixin class $AppEvent_QualityCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_QualityCopyWith(AppEvent_Quality value, $Res Function(AppEvent_Quality) _then) = _$AppEvent_QualityCopyWithImpl;
@useResult
$Res call({
 String preset, int bitrate, int fps
});




}
/// @nodoc
class _$AppEvent_QualityCopyWithImpl<$Res>
    implements $AppEvent_QualityCopyWith<$Res> {
  _$AppEvent_QualityCopyWithImpl(this._self, this._then);

  final AppEvent_Quality _self;
  final $Res Function(AppEvent_Quality) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? preset = null,Object? bitrate = null,Object? fps = null,}) {
  return _then(AppEvent_Quality(
preset: null == preset ? _self.preset : preset // ignore: cast_nullable_to_non_nullable
as String,bitrate: null == bitrate ? _self.bitrate : bitrate // ignore: cast_nullable_to_non_nullable
as int,fps: null == fps ? _self.fps : fps // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class AppEvent_Sas extends AppEvent {
  const AppEvent_Sas({this.failure}): super._();
  

 final  String? failure;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_SasCopyWith<AppEvent_Sas> get copyWith => _$AppEvent_SasCopyWithImpl<AppEvent_Sas>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Sas&&(identical(other.failure, failure) || other.failure == failure));
}


@override
int get hashCode {
    return Object.hash(runtimeType,failure);
}

@override
String toString() {
    return 'AppEvent.sas(failure: $failure)';
}


}

/// @nodoc
abstract mixin class $AppEvent_SasCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_SasCopyWith(AppEvent_Sas value, $Res Function(AppEvent_Sas) _then) = _$AppEvent_SasCopyWithImpl;
@useResult
$Res call({
 String? failure
});




}
/// @nodoc
class _$AppEvent_SasCopyWithImpl<$Res>
    implements $AppEvent_SasCopyWith<$Res> {
  _$AppEvent_SasCopyWithImpl(this._self, this._then);

  final AppEvent_Sas _self;
  final $Res Function(AppEvent_Sas) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? failure = freezed,}) {
  return _then(AppEvent_Sas(
failure: freezed == failure ? _self.failure : failure // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class AppEvent_Outputs extends AppEvent {
  const AppEvent_Outputs({required  List<SoundOutput> outputs, required this.selected, required this.sound, required this.error}): _outputs = outputs,super._();
  

 final  List<SoundOutput> _outputs;
 List<SoundOutput> get outputs {
  if (_outputs is EqualUnmodifiableListView) return _outputs;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_outputs);
}

 final  String selected;
 final  bool sound;
 final  String error;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_OutputsCopyWith<AppEvent_Outputs> get copyWith => _$AppEvent_OutputsCopyWithImpl<AppEvent_Outputs>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Outputs&&const DeepCollectionEquality().equals(other.outputs, _outputs)&&(identical(other.selected, selected) || other.selected == selected)&&(identical(other.sound, sound) || other.sound == sound)&&(identical(other.error, error) || other.error == error));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_outputs),selected,sound,error);
}

@override
String toString() {
    return 'AppEvent.outputs(outputs: $outputs, selected: $selected, sound: $sound, error: $error)';
}


}

/// @nodoc
abstract mixin class $AppEvent_OutputsCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_OutputsCopyWith(AppEvent_Outputs value, $Res Function(AppEvent_Outputs) _then) = _$AppEvent_OutputsCopyWithImpl;
@useResult
$Res call({
 List<SoundOutput> outputs, String selected, bool sound, String error
});




}
/// @nodoc
class _$AppEvent_OutputsCopyWithImpl<$Res>
    implements $AppEvent_OutputsCopyWith<$Res> {
  _$AppEvent_OutputsCopyWithImpl(this._self, this._then);

  final AppEvent_Outputs _self;
  final $Res Function(AppEvent_Outputs) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? outputs = null,Object? selected = null,Object? sound = null,Object? error = null,}) {
  return _then(AppEvent_Outputs(
outputs: null == outputs ? _self._outputs : outputs // ignore: cast_nullable_to_non_nullable
as List<SoundOutput>,selected: null == selected ? _self.selected : selected // ignore: cast_nullable_to_non_nullable
as String,sound: null == sound ? _self.sound : sound // ignore: cast_nullable_to_non_nullable
as bool,error: null == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_Metrics extends AppEvent {
  const AppEvent_Metrics({required this.op, required this.data}): super._();
  

 final  int op;
 final  String data;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_MetricsCopyWith<AppEvent_Metrics> get copyWith => _$AppEvent_MetricsCopyWithImpl<AppEvent_Metrics>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Metrics&&(identical(other.op, op) || other.op == op)&&(identical(other.data, data) || other.data == data));
}


@override
int get hashCode {
    return Object.hash(runtimeType,op,data);
}

@override
String toString() {
    return 'AppEvent.metrics(op: $op, data: $data)';
}


}

/// @nodoc
abstract mixin class $AppEvent_MetricsCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_MetricsCopyWith(AppEvent_Metrics value, $Res Function(AppEvent_Metrics) _then) = _$AppEvent_MetricsCopyWithImpl;
@useResult
$Res call({
 int op, String data
});




}
/// @nodoc
class _$AppEvent_MetricsCopyWithImpl<$Res>
    implements $AppEvent_MetricsCopyWith<$Res> {
  _$AppEvent_MetricsCopyWithImpl(this._self, this._then);

  final AppEvent_Metrics _self;
  final $Res Function(AppEvent_Metrics) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? op = null,Object? data = null,}) {
  return _then(AppEvent_Metrics(
op: null == op ? _self.op : op // ignore: cast_nullable_to_non_nullable
as int,data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_NumbersReady extends AppEvent {
  const AppEvent_NumbersReady({required this.machine}): super._();
  

 final  String machine;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_NumbersReadyCopyWith<AppEvent_NumbersReady> get copyWith => _$AppEvent_NumbersReadyCopyWithImpl<AppEvent_NumbersReady>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_NumbersReady&&(identical(other.machine, machine) || other.machine == machine));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine);
}

@override
String toString() {
    return 'AppEvent.numbersReady(machine: $machine)';
}


}

/// @nodoc
abstract mixin class $AppEvent_NumbersReadyCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_NumbersReadyCopyWith(AppEvent_NumbersReady value, $Res Function(AppEvent_NumbersReady) _then) = _$AppEvent_NumbersReadyCopyWithImpl;
@useResult
$Res call({
 String machine
});




}
/// @nodoc
class _$AppEvent_NumbersReadyCopyWithImpl<$Res>
    implements $AppEvent_NumbersReadyCopyWith<$Res> {
  _$AppEvent_NumbersReadyCopyWithImpl(this._self, this._then);

  final AppEvent_NumbersReady _self;
  final $Res Function(AppEvent_NumbersReady) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,}) {
  return _then(AppEvent_NumbersReady(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_Numbers extends AppEvent {
  const AppEvent_Numbers({required this.machine, required this.op, required this.data}): super._();
  

 final  String machine;
 final  int op;
 final  String data;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_NumbersCopyWith<AppEvent_Numbers> get copyWith => _$AppEvent_NumbersCopyWithImpl<AppEvent_Numbers>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Numbers&&(identical(other.machine, machine) || other.machine == machine)&&(identical(other.op, op) || other.op == op)&&(identical(other.data, data) || other.data == data));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine,op,data);
}

@override
String toString() {
    return 'AppEvent.numbers(machine: $machine, op: $op, data: $data)';
}


}

/// @nodoc
abstract mixin class $AppEvent_NumbersCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_NumbersCopyWith(AppEvent_Numbers value, $Res Function(AppEvent_Numbers) _then) = _$AppEvent_NumbersCopyWithImpl;
@useResult
$Res call({
 String machine, int op, String data
});




}
/// @nodoc
class _$AppEvent_NumbersCopyWithImpl<$Res>
    implements $AppEvent_NumbersCopyWith<$Res> {
  _$AppEvent_NumbersCopyWithImpl(this._self, this._then);

  final AppEvent_Numbers _self;
  final $Res Function(AppEvent_Numbers) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,Object? op = null,Object? data = null,}) {
  return _then(AppEvent_Numbers(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,op: null == op ? _self.op : op // ignore: cast_nullable_to_non_nullable
as int,data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_NoNumbers extends AppEvent {
  const AppEvent_NoNumbers({required this.machine, this.reason}): super._();
  

 final  String machine;
 final  String? reason;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_NoNumbersCopyWith<AppEvent_NoNumbers> get copyWith => _$AppEvent_NoNumbersCopyWithImpl<AppEvent_NoNumbers>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_NoNumbers&&(identical(other.machine, machine) || other.machine == machine)&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine,reason);
}

@override
String toString() {
    return 'AppEvent.noNumbers(machine: $machine, reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AppEvent_NoNumbersCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_NoNumbersCopyWith(AppEvent_NoNumbers value, $Res Function(AppEvent_NoNumbers) _then) = _$AppEvent_NoNumbersCopyWithImpl;
@useResult
$Res call({
 String machine, String? reason
});




}
/// @nodoc
class _$AppEvent_NoNumbersCopyWithImpl<$Res>
    implements $AppEvent_NoNumbersCopyWith<$Res> {
  _$AppEvent_NoNumbersCopyWithImpl(this._self, this._then);

  final AppEvent_NoNumbers _self;
  final $Res Function(AppEvent_NoNumbers) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,Object? reason = freezed,}) {
  return _then(AppEvent_NoNumbers(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,reason: freezed == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class AppEvent_Config extends AppEvent {
  const AppEvent_Config({required this.config}): super._();
  

 final  String config;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ConfigCopyWith<AppEvent_Config> get copyWith => _$AppEvent_ConfigCopyWithImpl<AppEvent_Config>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Config&&(identical(other.config, config) || other.config == config));
}


@override
int get hashCode {
    return Object.hash(runtimeType,config);
}

@override
String toString() {
    return 'AppEvent.config(config: $config)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ConfigCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ConfigCopyWith(AppEvent_Config value, $Res Function(AppEvent_Config) _then) = _$AppEvent_ConfigCopyWithImpl;
@useResult
$Res call({
 String config
});




}
/// @nodoc
class _$AppEvent_ConfigCopyWithImpl<$Res>
    implements $AppEvent_ConfigCopyWith<$Res> {
  _$AppEvent_ConfigCopyWithImpl(this._self, this._then);

  final AppEvent_Config _self;
  final $Res Function(AppEvent_Config) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? config = null,}) {
  return _then(AppEvent_Config(
config: null == config ? _self.config : config // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_ProcessEnded extends AppEvent {
  const AppEvent_ProcessEnded({required this.pid, required this.name, this.failure}): super._();
  

 final  PlatformInt64 pid;
 final  String name;
 final  String? failure;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ProcessEndedCopyWith<AppEvent_ProcessEnded> get copyWith => _$AppEvent_ProcessEndedCopyWithImpl<AppEvent_ProcessEnded>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_ProcessEnded&&(identical(other.pid, pid) || other.pid == pid)&&(identical(other.name, name) || other.name == name)&&(identical(other.failure, failure) || other.failure == failure));
}


@override
int get hashCode {
    return Object.hash(runtimeType,pid,name,failure);
}

@override
String toString() {
    return 'AppEvent.processEnded(pid: $pid, name: $name, failure: $failure)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ProcessEndedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ProcessEndedCopyWith(AppEvent_ProcessEnded value, $Res Function(AppEvent_ProcessEnded) _then) = _$AppEvent_ProcessEndedCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 pid, String name, String? failure
});




}
/// @nodoc
class _$AppEvent_ProcessEndedCopyWithImpl<$Res>
    implements $AppEvent_ProcessEndedCopyWith<$Res> {
  _$AppEvent_ProcessEndedCopyWithImpl(this._self, this._then);

  final AppEvent_ProcessEnded _self;
  final $Res Function(AppEvent_ProcessEnded) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? pid = null,Object? name = null,Object? failure = freezed,}) {
  return _then(AppEvent_ProcessEnded(
pid: null == pid ? _self.pid : pid // ignore: cast_nullable_to_non_nullable
as PlatformInt64,name: null == name ? _self.name : name // ignore: cast_nullable_to_non_nullable
as String,failure: freezed == failure ? _self.failure : failure // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class AppEvent_Stats extends AppEvent {
  const AppEvent_Stats({required this.stats}): super._();
  

 final  Stats stats;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_StatsCopyWith<AppEvent_Stats> get copyWith => _$AppEvent_StatsCopyWithImpl<AppEvent_Stats>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Stats&&(identical(other.stats, stats) || other.stats == stats));
}


@override
int get hashCode {
    return Object.hash(runtimeType,stats);
}

@override
String toString() {
    return 'AppEvent.stats(stats: $stats)';
}


}

/// @nodoc
abstract mixin class $AppEvent_StatsCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_StatsCopyWith(AppEvent_Stats value, $Res Function(AppEvent_Stats) _then) = _$AppEvent_StatsCopyWithImpl;
@useResult
$Res call({
 Stats stats
});




}
/// @nodoc
class _$AppEvent_StatsCopyWithImpl<$Res>
    implements $AppEvent_StatsCopyWith<$Res> {
  _$AppEvent_StatsCopyWithImpl(this._self, this._then);

  final AppEvent_Stats _self;
  final $Res Function(AppEvent_Stats) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? stats = null,}) {
  return _then(AppEvent_Stats(
stats: null == stats ? _self.stats : stats // ignore: cast_nullable_to_non_nullable
as Stats,
  ));
}


}

/// @nodoc


class AppEvent_Shell extends AppEvent {
  const AppEvent_Shell({required this.op, required this.header, required this.data}): super._();
  

 final  int op;
 final  String header;
 final  Uint8List data;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ShellCopyWith<AppEvent_Shell> get copyWith => _$AppEvent_ShellCopyWithImpl<AppEvent_Shell>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Shell&&(identical(other.op, op) || other.op == op)&&(identical(other.header, header) || other.header == header)&&const DeepCollectionEquality().equals(other.data, data));
}


@override
int get hashCode {
    return Object.hash(runtimeType,op,header,const DeepCollectionEquality().hash(data));
}

@override
String toString() {
    return 'AppEvent.shell(op: $op, header: $header, data: $data)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ShellCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ShellCopyWith(AppEvent_Shell value, $Res Function(AppEvent_Shell) _then) = _$AppEvent_ShellCopyWithImpl;
@useResult
$Res call({
 int op, String header, Uint8List data
});




}
/// @nodoc
class _$AppEvent_ShellCopyWithImpl<$Res>
    implements $AppEvent_ShellCopyWith<$Res> {
  _$AppEvent_ShellCopyWithImpl(this._self, this._then);

  final AppEvent_Shell _self;
  final $Res Function(AppEvent_Shell) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? op = null,Object? header = null,Object? data = null,}) {
  return _then(AppEvent_Shell(
op: null == op ? _self.op : op // ignore: cast_nullable_to_non_nullable
as int,header: null == header ? _self.header : header // ignore: cast_nullable_to_non_nullable
as String,data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as Uint8List,
  ));
}


}

/// @nodoc


class AppEvent_SignedIn extends AppEvent {
  const AppEvent_SignedIn({required this.id, required this.account, this.problem}): super._();
  

 final  String id;
 final  String account;
 final  String? problem;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_SignedInCopyWith<AppEvent_SignedIn> get copyWith => _$AppEvent_SignedInCopyWithImpl<AppEvent_SignedIn>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_SignedIn&&(identical(other.id, id) || other.id == id)&&(identical(other.account, account) || other.account == account)&&(identical(other.problem, problem) || other.problem == problem));
}


@override
int get hashCode {
    return Object.hash(runtimeType,id,account,problem);
}

@override
String toString() {
    return 'AppEvent.signedIn(id: $id, account: $account, problem: $problem)';
}


}

/// @nodoc
abstract mixin class $AppEvent_SignedInCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_SignedInCopyWith(AppEvent_SignedIn value, $Res Function(AppEvent_SignedIn) _then) = _$AppEvent_SignedInCopyWithImpl;
@useResult
$Res call({
 String id, String account, String? problem
});




}
/// @nodoc
class _$AppEvent_SignedInCopyWithImpl<$Res>
    implements $AppEvent_SignedInCopyWith<$Res> {
  _$AppEvent_SignedInCopyWithImpl(this._self, this._then);

  final AppEvent_SignedIn _self;
  final $Res Function(AppEvent_SignedIn) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? id = null,Object? account = null,Object? problem = freezed,}) {
  return _then(AppEvent_SignedIn(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,account: null == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as String,problem: freezed == problem ? _self.problem : problem // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class AppEvent_Files extends AppEvent {
  const AppEvent_Files({required this.files}): super._();
  

 final  FilesNow files;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_FilesCopyWith<AppEvent_Files> get copyWith => _$AppEvent_FilesCopyWithImpl<AppEvent_Files>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Files&&(identical(other.files, files) || other.files == files));
}


@override
int get hashCode {
    return Object.hash(runtimeType,files);
}

@override
String toString() {
    return 'AppEvent.files(files: $files)';
}


}

/// @nodoc
abstract mixin class $AppEvent_FilesCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_FilesCopyWith(AppEvent_Files value, $Res Function(AppEvent_Files) _then) = _$AppEvent_FilesCopyWithImpl;
@useResult
$Res call({
 FilesNow files
});




}
/// @nodoc
class _$AppEvent_FilesCopyWithImpl<$Res>
    implements $AppEvent_FilesCopyWith<$Res> {
  _$AppEvent_FilesCopyWithImpl(this._self, this._then);

  final AppEvent_Files _self;
  final $Res Function(AppEvent_Files) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? files = null,}) {
  return _then(AppEvent_Files(
files: null == files ? _self.files : files // ignore: cast_nullable_to_non_nullable
as FilesNow,
  ));
}


}

/// @nodoc


class AppEvent_Clipboard extends AppEvent {
  const AppEvent_Clipboard({required this.text, required this.pushed}): super._();
  

 final  String text;
 final  bool pushed;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ClipboardCopyWith<AppEvent_Clipboard> get copyWith => _$AppEvent_ClipboardCopyWithImpl<AppEvent_Clipboard>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Clipboard&&(identical(other.text, text) || other.text == text)&&(identical(other.pushed, pushed) || other.pushed == pushed));
}


@override
int get hashCode {
    return Object.hash(runtimeType,text,pushed);
}

@override
String toString() {
    return 'AppEvent.clipboard(text: $text, pushed: $pushed)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ClipboardCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ClipboardCopyWith(AppEvent_Clipboard value, $Res Function(AppEvent_Clipboard) _then) = _$AppEvent_ClipboardCopyWithImpl;
@useResult
$Res call({
 String text, bool pushed
});




}
/// @nodoc
class _$AppEvent_ClipboardCopyWithImpl<$Res>
    implements $AppEvent_ClipboardCopyWith<$Res> {
  _$AppEvent_ClipboardCopyWithImpl(this._self, this._then);

  final AppEvent_Clipboard _self;
  final $Res Function(AppEvent_Clipboard) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? text = null,Object? pushed = null,}) {
  return _then(AppEvent_Clipboard(
text: null == text ? _self.text : text // ignore: cast_nullable_to_non_nullable
as String,pushed: null == pushed ? _self.pushed : pushed // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class AppEvent_Picture extends AppEvent {
  const AppEvent_Picture({required this.png, required this.pushed}): super._();
  

 final  Uint8List png;
 final  bool pushed;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_PictureCopyWith<AppEvent_Picture> get copyWith => _$AppEvent_PictureCopyWithImpl<AppEvent_Picture>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Picture&&const DeepCollectionEquality().equals(other.png, png)&&(identical(other.pushed, pushed) || other.pushed == pushed));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(png),pushed);
}

@override
String toString() {
    return 'AppEvent.picture(png: $png, pushed: $pushed)';
}


}

/// @nodoc
abstract mixin class $AppEvent_PictureCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_PictureCopyWith(AppEvent_Picture value, $Res Function(AppEvent_Picture) _then) = _$AppEvent_PictureCopyWithImpl;
@useResult
$Res call({
 Uint8List png, bool pushed
});




}
/// @nodoc
class _$AppEvent_PictureCopyWithImpl<$Res>
    implements $AppEvent_PictureCopyWith<$Res> {
  _$AppEvent_PictureCopyWithImpl(this._self, this._then);

  final AppEvent_Picture _self;
  final $Res Function(AppEvent_Picture) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? png = null,Object? pushed = null,}) {
  return _then(AppEvent_Picture(
png: null == png ? _self.png : png // ignore: cast_nullable_to_non_nullable
as Uint8List,pushed: null == pushed ? _self.pushed : pushed // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class AppEvent_PictureComing extends AppEvent {
  const AppEvent_PictureComing(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_PictureComing);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'AppEvent.pictureComing()';
}


}




/// @nodoc


class AppEvent_PictureTooLarge extends AppEvent {
  const AppEvent_PictureTooLarge({required this.pushed}): super._();
  

 final  bool pushed;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_PictureTooLargeCopyWith<AppEvent_PictureTooLarge> get copyWith => _$AppEvent_PictureTooLargeCopyWithImpl<AppEvent_PictureTooLarge>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_PictureTooLarge&&(identical(other.pushed, pushed) || other.pushed == pushed));
}


@override
int get hashCode {
    return Object.hash(runtimeType,pushed);
}

@override
String toString() {
    return 'AppEvent.pictureTooLarge(pushed: $pushed)';
}


}

/// @nodoc
abstract mixin class $AppEvent_PictureTooLargeCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_PictureTooLargeCopyWith(AppEvent_PictureTooLarge value, $Res Function(AppEvent_PictureTooLarge) _then) = _$AppEvent_PictureTooLargeCopyWithImpl;
@useResult
$Res call({
 bool pushed
});




}
/// @nodoc
class _$AppEvent_PictureTooLargeCopyWithImpl<$Res>
    implements $AppEvent_PictureTooLargeCopyWith<$Res> {
  _$AppEvent_PictureTooLargeCopyWithImpl(this._self, this._then);

  final AppEvent_PictureTooLarge _self;
  final $Res Function(AppEvent_PictureTooLarge) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? pushed = null,}) {
  return _then(AppEvent_PictureTooLarge(
pushed: null == pushed ? _self.pushed : pushed // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class AppEvent_PicturePasted extends AppEvent {
  const AppEvent_PicturePasted({this.failure}): super._();
  

 final  String? failure;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_PicturePastedCopyWith<AppEvent_PicturePasted> get copyWith => _$AppEvent_PicturePastedCopyWithImpl<AppEvent_PicturePasted>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_PicturePasted&&(identical(other.failure, failure) || other.failure == failure));
}


@override
int get hashCode {
    return Object.hash(runtimeType,failure);
}

@override
String toString() {
    return 'AppEvent.picturePasted(failure: $failure)';
}


}

/// @nodoc
abstract mixin class $AppEvent_PicturePastedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_PicturePastedCopyWith(AppEvent_PicturePasted value, $Res Function(AppEvent_PicturePasted) _then) = _$AppEvent_PicturePastedCopyWithImpl;
@useResult
$Res call({
 String? failure
});




}
/// @nodoc
class _$AppEvent_PicturePastedCopyWithImpl<$Res>
    implements $AppEvent_PicturePastedCopyWith<$Res> {
  _$AppEvent_PicturePastedCopyWithImpl(this._self, this._then);

  final AppEvent_PicturePasted _self;
  final $Res Function(AppEvent_PicturePasted) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? failure = freezed,}) {
  return _then(AppEvent_PicturePasted(
failure: freezed == failure ? _self.failure : failure // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class AppEvent_VideoFailed extends AppEvent {
  const AppEvent_VideoFailed({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_VideoFailedCopyWith<AppEvent_VideoFailed> get copyWith => _$AppEvent_VideoFailedCopyWithImpl<AppEvent_VideoFailed>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_VideoFailed&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,reason);
}

@override
String toString() {
    return 'AppEvent.videoFailed(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AppEvent_VideoFailedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_VideoFailedCopyWith(AppEvent_VideoFailed value, $Res Function(AppEvent_VideoFailed) _then) = _$AppEvent_VideoFailedCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$AppEvent_VideoFailedCopyWithImpl<$Res>
    implements $AppEvent_VideoFailedCopyWith<$Res> {
  _$AppEvent_VideoFailedCopyWithImpl(this._self, this._then);

  final AppEvent_VideoFailed _self;
  final $Res Function(AppEvent_VideoFailed) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(AppEvent_VideoFailed(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_SoundFailed extends AppEvent {
  const AppEvent_SoundFailed({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_SoundFailedCopyWith<AppEvent_SoundFailed> get copyWith => _$AppEvent_SoundFailedCopyWithImpl<AppEvent_SoundFailed>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_SoundFailed&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,reason);
}

@override
String toString() {
    return 'AppEvent.soundFailed(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AppEvent_SoundFailedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_SoundFailedCopyWith(AppEvent_SoundFailed value, $Res Function(AppEvent_SoundFailed) _then) = _$AppEvent_SoundFailedCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$AppEvent_SoundFailedCopyWithImpl<$Res>
    implements $AppEvent_SoundFailedCopyWith<$Res> {
  _$AppEvent_SoundFailedCopyWithImpl(this._self, this._then);

  final AppEvent_SoundFailed _self;
  final $Res Function(AppEvent_SoundFailed) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(AppEvent_SoundFailed(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_Offline extends AppEvent {
  const AppEvent_Offline(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Offline);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'AppEvent.offline()';
}


}




/// @nodoc


class AppEvent_Refused extends AppEvent {
  const AppEvent_Refused({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_RefusedCopyWith<AppEvent_Refused> get copyWith => _$AppEvent_RefusedCopyWithImpl<AppEvent_Refused>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Refused&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,reason);
}

@override
String toString() {
    return 'AppEvent.refused(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AppEvent_RefusedCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_RefusedCopyWith(AppEvent_Refused value, $Res Function(AppEvent_Refused) _then) = _$AppEvent_RefusedCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$AppEvent_RefusedCopyWithImpl<$Res>
    implements $AppEvent_RefusedCopyWith<$Res> {
  _$AppEvent_RefusedCopyWithImpl(this._self, this._then);

  final AppEvent_Refused _self;
  final $Res Function(AppEvent_Refused) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(AppEvent_Refused(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_Connected extends AppEvent {
  const AppEvent_Connected(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Connected);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'AppEvent.connected()';
}


}




/// @nodoc


class AppEvent_Reconnecting extends AppEvent {
  const AppEvent_Reconnecting({required this.reason}): super._();
  

 final  String reason;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ReconnectingCopyWith<AppEvent_Reconnecting> get copyWith => _$AppEvent_ReconnectingCopyWithImpl<AppEvent_Reconnecting>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Reconnecting&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,reason);
}

@override
String toString() {
    return 'AppEvent.reconnecting(reason: $reason)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ReconnectingCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ReconnectingCopyWith(AppEvent_Reconnecting value, $Res Function(AppEvent_Reconnecting) _then) = _$AppEvent_ReconnectingCopyWithImpl;
@useResult
$Res call({
 String reason
});




}
/// @nodoc
class _$AppEvent_ReconnectingCopyWithImpl<$Res>
    implements $AppEvent_ReconnectingCopyWith<$Res> {
  _$AppEvent_ReconnectingCopyWithImpl(this._self, this._then);

  final AppEvent_Reconnecting _self;
  final $Res Function(AppEvent_Reconnecting) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,}) {
  return _then(AppEvent_Reconnecting(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_OwnerSeen extends AppEvent {
  const AppEvent_OwnerSeen({required this.email, required this.key}): super._();
  

 final  String email;
 final  String key;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_OwnerSeenCopyWith<AppEvent_OwnerSeen> get copyWith => _$AppEvent_OwnerSeenCopyWithImpl<AppEvent_OwnerSeen>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_OwnerSeen&&(identical(other.email, email) || other.email == email)&&(identical(other.key, key) || other.key == key));
}


@override
int get hashCode {
    return Object.hash(runtimeType,email,key);
}

@override
String toString() {
    return 'AppEvent.ownerSeen(email: $email, key: $key)';
}


}

/// @nodoc
abstract mixin class $AppEvent_OwnerSeenCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_OwnerSeenCopyWith(AppEvent_OwnerSeen value, $Res Function(AppEvent_OwnerSeen) _then) = _$AppEvent_OwnerSeenCopyWithImpl;
@useResult
$Res call({
 String email, String key
});




}
/// @nodoc
class _$AppEvent_OwnerSeenCopyWithImpl<$Res>
    implements $AppEvent_OwnerSeenCopyWith<$Res> {
  _$AppEvent_OwnerSeenCopyWithImpl(this._self, this._then);

  final AppEvent_OwnerSeen _self;
  final $Res Function(AppEvent_OwnerSeen) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? email = null,Object? key = null,}) {
  return _then(AppEvent_OwnerSeen(
email: null == email ? _self.email : email // ignore: cast_nullable_to_non_nullable
as String,key: null == key ? _self.key : key // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class AppEvent_ListSeen extends AppEvent {
  const AppEvent_ListSeen({required this.fleet, required this.number}): super._();
  

 final  String fleet;
 final  PlatformInt64 number;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_ListSeenCopyWith<AppEvent_ListSeen> get copyWith => _$AppEvent_ListSeenCopyWithImpl<AppEvent_ListSeen>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_ListSeen&&(identical(other.fleet, fleet) || other.fleet == fleet)&&(identical(other.number, number) || other.number == number));
}


@override
int get hashCode {
    return Object.hash(runtimeType,fleet,number);
}

@override
String toString() {
    return 'AppEvent.listSeen(fleet: $fleet, number: $number)';
}


}

/// @nodoc
abstract mixin class $AppEvent_ListSeenCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_ListSeenCopyWith(AppEvent_ListSeen value, $Res Function(AppEvent_ListSeen) _then) = _$AppEvent_ListSeenCopyWithImpl;
@useResult
$Res call({
 String fleet, PlatformInt64 number
});




}
/// @nodoc
class _$AppEvent_ListSeenCopyWithImpl<$Res>
    implements $AppEvent_ListSeenCopyWith<$Res> {
  _$AppEvent_ListSeenCopyWithImpl(this._self, this._then);

  final AppEvent_ListSeen _self;
  final $Res Function(AppEvent_ListSeen) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? fleet = null,Object? number = null,}) {
  return _then(AppEvent_ListSeen(
fleet: null == fleet ? _self.fleet : fleet // ignore: cast_nullable_to_non_nullable
as String,number: null == number ? _self.number : number // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc


class AppEvent_SignedOut extends AppEvent {
  const AppEvent_SignedOut({required this.reason, required this.over}): super._();
  

 final  String reason;
 final  bool over;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_SignedOutCopyWith<AppEvent_SignedOut> get copyWith => _$AppEvent_SignedOutCopyWithImpl<AppEvent_SignedOut>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_SignedOut&&(identical(other.reason, reason) || other.reason == reason)&&(identical(other.over, over) || other.over == over));
}


@override
int get hashCode {
    return Object.hash(runtimeType,reason,over);
}

@override
String toString() {
    return 'AppEvent.signedOut(reason: $reason, over: $over)';
}


}

/// @nodoc
abstract mixin class $AppEvent_SignedOutCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_SignedOutCopyWith(AppEvent_SignedOut value, $Res Function(AppEvent_SignedOut) _then) = _$AppEvent_SignedOutCopyWithImpl;
@useResult
$Res call({
 String reason, bool over
});




}
/// @nodoc
class _$AppEvent_SignedOutCopyWithImpl<$Res>
    implements $AppEvent_SignedOutCopyWith<$Res> {
  _$AppEvent_SignedOutCopyWithImpl(this._self, this._then);

  final AppEvent_SignedOut _self;
  final $Res Function(AppEvent_SignedOut) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? reason = null,Object? over = null,}) {
  return _then(AppEvent_SignedOut(
reason: null == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String,over: null == over ? _self.over : over // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$LocalFile {

 Object get field0;



@override
bool operator ==(Object other) {
  final _this = this as LocalFile;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is LocalFile&&const DeepCollectionEquality().equals(other.field0, _this.field0));
}


@override
int get hashCode {
  final _this = this as LocalFile;
  return Object.hash(runtimeType,const DeepCollectionEquality().hash(_this.field0));
}

@override
String toString() {
  final _this = this as LocalFile;
  return 'LocalFile(field0: ${_this.field0})';
}


}

/// @nodoc
class $LocalFileCopyWith<$Res>  {
$LocalFileCopyWith(LocalFile _, $Res Function(LocalFile) __);
}


/// Adds pattern-matching-related methods to [LocalFile].
extension LocalFilePatterns on LocalFile {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( LocalFile_Path value)?  path,TResult Function( LocalFile_Descriptor value)?  descriptor,required TResult orElse(),}){
final _that = this;
switch (_that) {
case LocalFile_Path() when path != null:
return path(_that);case LocalFile_Descriptor() when descriptor != null:
return descriptor(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( LocalFile_Path value)  path,required TResult Function( LocalFile_Descriptor value)  descriptor,}){
final _that = this;
switch (_that) {
case LocalFile_Path():
return path(_that);case LocalFile_Descriptor():
return descriptor(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( LocalFile_Path value)?  path,TResult? Function( LocalFile_Descriptor value)?  descriptor,}){
final _that = this;
switch (_that) {
case LocalFile_Path() when path != null:
return path(_that);case LocalFile_Descriptor() when descriptor != null:
return descriptor(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String field0)?  path,TResult Function( int field0)?  descriptor,required TResult orElse(),}) {final _that = this;
switch (_that) {
case LocalFile_Path() when path != null:
return path(_that.field0);case LocalFile_Descriptor() when descriptor != null:
return descriptor(_that.field0);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String field0)  path,required TResult Function( int field0)  descriptor,}) {final _that = this;
switch (_that) {
case LocalFile_Path():
return path(_that.field0);case LocalFile_Descriptor():
return descriptor(_that.field0);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String field0)?  path,TResult? Function( int field0)?  descriptor,}) {final _that = this;
switch (_that) {
case LocalFile_Path() when path != null:
return path(_that.field0);case LocalFile_Descriptor() when descriptor != null:
return descriptor(_that.field0);case _:
  return null;

}
}

}

/// @nodoc


class LocalFile_Path extends LocalFile {
  const LocalFile_Path(this.field0): super._();
  

@override final  String field0;

/// Create a copy of LocalFile
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$LocalFile_PathCopyWith<LocalFile_Path> get copyWith => _$LocalFile_PathCopyWithImpl<LocalFile_Path>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is LocalFile_Path&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'LocalFile.path(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $LocalFile_PathCopyWith<$Res> implements $LocalFileCopyWith<$Res> {
  factory $LocalFile_PathCopyWith(LocalFile_Path value, $Res Function(LocalFile_Path) _then) = _$LocalFile_PathCopyWithImpl;
@useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$LocalFile_PathCopyWithImpl<$Res>
    implements $LocalFile_PathCopyWith<$Res> {
  _$LocalFile_PathCopyWithImpl(this._self, this._then);

  final LocalFile_Path _self;
  final $Res Function(LocalFile_Path) _then;

/// Create a copy of LocalFile
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(LocalFile_Path(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class LocalFile_Descriptor extends LocalFile {
  const LocalFile_Descriptor(this.field0): super._();
  

@override final  int field0;

/// Create a copy of LocalFile
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$LocalFile_DescriptorCopyWith<LocalFile_Descriptor> get copyWith => _$LocalFile_DescriptorCopyWithImpl<LocalFile_Descriptor>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is LocalFile_Descriptor&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'LocalFile.descriptor(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $LocalFile_DescriptorCopyWith<$Res> implements $LocalFileCopyWith<$Res> {
  factory $LocalFile_DescriptorCopyWith(LocalFile_Descriptor value, $Res Function(LocalFile_Descriptor) _then) = _$LocalFile_DescriptorCopyWithImpl;
@useResult
$Res call({
 int field0
});




}
/// @nodoc
class _$LocalFile_DescriptorCopyWithImpl<$Res>
    implements $LocalFile_DescriptorCopyWith<$Res> {
  _$LocalFile_DescriptorCopyWithImpl(this._self, this._then);

  final LocalFile_Descriptor _self;
  final $Res Function(LocalFile_Descriptor) _then;

/// Create a copy of LocalFile
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(LocalFile_Descriptor(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc
mixin _$Placed {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is Placed);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'Placed()';
}


}

/// @nodoc
class $PlacedCopyWith<$Res>  {
$PlacedCopyWith(Placed _, $Res Function(Placed) __);
}


/// Adds pattern-matching-related methods to [Placed].
extension PlacedPatterns on Placed {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( Placed_Waiting value)?  waiting,TResult Function( Placed_There value)?  there,TResult Function( Placed_Not value)?  not,required TResult orElse(),}){
final _that = this;
switch (_that) {
case Placed_Waiting() when waiting != null:
return waiting(_that);case Placed_There() when there != null:
return there(_that);case Placed_Not() when not != null:
return not(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( Placed_Waiting value)  waiting,required TResult Function( Placed_There value)  there,required TResult Function( Placed_Not value)  not,}){
final _that = this;
switch (_that) {
case Placed_Waiting():
return waiting(_that);case Placed_There():
return there(_that);case Placed_Not():
return not(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( Placed_Waiting value)?  waiting,TResult? Function( Placed_There value)?  there,TResult? Function( Placed_Not value)?  not,}){
final _that = this;
switch (_that) {
case Placed_Waiting() when waiting != null:
return waiting(_that);case Placed_There() when there != null:
return there(_that);case Placed_Not() when not != null:
return not(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  waiting,TResult Function()?  there,TResult Function( String field0)?  not,required TResult orElse(),}) {final _that = this;
switch (_that) {
case Placed_Waiting() when waiting != null:
return waiting();case Placed_There() when there != null:
return there();case Placed_Not() when not != null:
return not(_that.field0);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  waiting,required TResult Function()  there,required TResult Function( String field0)  not,}) {final _that = this;
switch (_that) {
case Placed_Waiting():
return waiting();case Placed_There():
return there();case Placed_Not():
return not(_that.field0);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  waiting,TResult? Function()?  there,TResult? Function( String field0)?  not,}) {final _that = this;
switch (_that) {
case Placed_Waiting() when waiting != null:
return waiting();case Placed_There() when there != null:
return there();case Placed_Not() when not != null:
return not(_that.field0);case _:
  return null;

}
}

}

/// @nodoc


class Placed_Waiting extends Placed {
  const Placed_Waiting(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is Placed_Waiting);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'Placed.waiting()';
}


}




/// @nodoc


class Placed_There extends Placed {
  const Placed_There(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is Placed_There);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'Placed.there()';
}


}




/// @nodoc


class Placed_Not extends Placed {
  const Placed_Not(this.field0): super._();
  

 final  String field0;

/// Create a copy of Placed
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$Placed_NotCopyWith<Placed_Not> get copyWith => _$Placed_NotCopyWithImpl<Placed_Not>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is Placed_Not&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'Placed.not(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $Placed_NotCopyWith<$Res> implements $PlacedCopyWith<$Res> {
  factory $Placed_NotCopyWith(Placed_Not value, $Res Function(Placed_Not) _then) = _$Placed_NotCopyWithImpl;
@useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$Placed_NotCopyWithImpl<$Res>
    implements $Placed_NotCopyWith<$Res> {
  _$Placed_NotCopyWithImpl(this._self, this._then);

  final Placed_Not _self;
  final $Res Function(Placed_Not) _then;

/// Create a copy of Placed
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(Placed_Not(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$ScriptEvent {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'ScriptEvent()';
}


}

/// @nodoc
class $ScriptEventCopyWith<$Res>  {
$ScriptEventCopyWith(ScriptEvent _, $Res Function(ScriptEvent) __);
}


/// Adds pattern-matching-related methods to [ScriptEvent].
extension ScriptEventPatterns on ScriptEvent {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( ScriptEvent_Machines value)?  machines,TResult Function( ScriptEvent_Ready value)?  ready,TResult Function( ScriptEvent_Elevated value)?  elevated,TResult Function( ScriptEvent_Message value)?  message,TResult Function( ScriptEvent_Ended value)?  ended,TResult Function( ScriptEvent_Refused value)?  refused,TResult Function( ScriptEvent_Reconnecting value)?  reconnecting,TResult Function( ScriptEvent_OwnerSeen value)?  ownerSeen,TResult Function( ScriptEvent_ListSeen value)?  listSeen,required TResult orElse(),}){
final _that = this;
switch (_that) {
case ScriptEvent_Machines() when machines != null:
return machines(_that);case ScriptEvent_Ready() when ready != null:
return ready(_that);case ScriptEvent_Elevated() when elevated != null:
return elevated(_that);case ScriptEvent_Message() when message != null:
return message(_that);case ScriptEvent_Ended() when ended != null:
return ended(_that);case ScriptEvent_Refused() when refused != null:
return refused(_that);case ScriptEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that);case ScriptEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that);case ScriptEvent_ListSeen() when listSeen != null:
return listSeen(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( ScriptEvent_Machines value)  machines,required TResult Function( ScriptEvent_Ready value)  ready,required TResult Function( ScriptEvent_Elevated value)  elevated,required TResult Function( ScriptEvent_Message value)  message,required TResult Function( ScriptEvent_Ended value)  ended,required TResult Function( ScriptEvent_Refused value)  refused,required TResult Function( ScriptEvent_Reconnecting value)  reconnecting,required TResult Function( ScriptEvent_OwnerSeen value)  ownerSeen,required TResult Function( ScriptEvent_ListSeen value)  listSeen,}){
final _that = this;
switch (_that) {
case ScriptEvent_Machines():
return machines(_that);case ScriptEvent_Ready():
return ready(_that);case ScriptEvent_Elevated():
return elevated(_that);case ScriptEvent_Message():
return message(_that);case ScriptEvent_Ended():
return ended(_that);case ScriptEvent_Refused():
return refused(_that);case ScriptEvent_Reconnecting():
return reconnecting(_that);case ScriptEvent_OwnerSeen():
return ownerSeen(_that);case ScriptEvent_ListSeen():
return listSeen(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( ScriptEvent_Machines value)?  machines,TResult? Function( ScriptEvent_Ready value)?  ready,TResult? Function( ScriptEvent_Elevated value)?  elevated,TResult? Function( ScriptEvent_Message value)?  message,TResult? Function( ScriptEvent_Ended value)?  ended,TResult? Function( ScriptEvent_Refused value)?  refused,TResult? Function( ScriptEvent_Reconnecting value)?  reconnecting,TResult? Function( ScriptEvent_OwnerSeen value)?  ownerSeen,TResult? Function( ScriptEvent_ListSeen value)?  listSeen,}){
final _that = this;
switch (_that) {
case ScriptEvent_Machines() when machines != null:
return machines(_that);case ScriptEvent_Ready() when ready != null:
return ready(_that);case ScriptEvent_Elevated() when elevated != null:
return elevated(_that);case ScriptEvent_Message() when message != null:
return message(_that);case ScriptEvent_Ended() when ended != null:
return ended(_that);case ScriptEvent_Refused() when refused != null:
return refused(_that);case ScriptEvent_Reconnecting() when reconnecting != null:
return reconnecting(_that);case ScriptEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that);case ScriptEvent_ListSeen() when listSeen != null:
return listSeen(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( List<Machine> machines)?  machines,TResult Function( String machine)?  ready,TResult Function( String machine,  bool elevated)?  elevated,TResult Function( String machine,  int op,  String header,  Uint8List data)?  message,TResult Function( String machine)?  ended,TResult Function( String machine,  String? reason)?  refused,TResult Function()?  reconnecting,TResult Function( String email,  String key)?  ownerSeen,TResult Function( String fleet,  PlatformInt64 number)?  listSeen,required TResult orElse(),}) {final _that = this;
switch (_that) {
case ScriptEvent_Machines() when machines != null:
return machines(_that.machines);case ScriptEvent_Ready() when ready != null:
return ready(_that.machine);case ScriptEvent_Elevated() when elevated != null:
return elevated(_that.machine,_that.elevated);case ScriptEvent_Message() when message != null:
return message(_that.machine,_that.op,_that.header,_that.data);case ScriptEvent_Ended() when ended != null:
return ended(_that.machine);case ScriptEvent_Refused() when refused != null:
return refused(_that.machine,_that.reason);case ScriptEvent_Reconnecting() when reconnecting != null:
return reconnecting();case ScriptEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that.email,_that.key);case ScriptEvent_ListSeen() when listSeen != null:
return listSeen(_that.fleet,_that.number);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( List<Machine> machines)  machines,required TResult Function( String machine)  ready,required TResult Function( String machine,  bool elevated)  elevated,required TResult Function( String machine,  int op,  String header,  Uint8List data)  message,required TResult Function( String machine)  ended,required TResult Function( String machine,  String? reason)  refused,required TResult Function()  reconnecting,required TResult Function( String email,  String key)  ownerSeen,required TResult Function( String fleet,  PlatformInt64 number)  listSeen,}) {final _that = this;
switch (_that) {
case ScriptEvent_Machines():
return machines(_that.machines);case ScriptEvent_Ready():
return ready(_that.machine);case ScriptEvent_Elevated():
return elevated(_that.machine,_that.elevated);case ScriptEvent_Message():
return message(_that.machine,_that.op,_that.header,_that.data);case ScriptEvent_Ended():
return ended(_that.machine);case ScriptEvent_Refused():
return refused(_that.machine,_that.reason);case ScriptEvent_Reconnecting():
return reconnecting();case ScriptEvent_OwnerSeen():
return ownerSeen(_that.email,_that.key);case ScriptEvent_ListSeen():
return listSeen(_that.fleet,_that.number);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( List<Machine> machines)?  machines,TResult? Function( String machine)?  ready,TResult? Function( String machine,  bool elevated)?  elevated,TResult? Function( String machine,  int op,  String header,  Uint8List data)?  message,TResult? Function( String machine)?  ended,TResult? Function( String machine,  String? reason)?  refused,TResult? Function()?  reconnecting,TResult? Function( String email,  String key)?  ownerSeen,TResult? Function( String fleet,  PlatformInt64 number)?  listSeen,}) {final _that = this;
switch (_that) {
case ScriptEvent_Machines() when machines != null:
return machines(_that.machines);case ScriptEvent_Ready() when ready != null:
return ready(_that.machine);case ScriptEvent_Elevated() when elevated != null:
return elevated(_that.machine,_that.elevated);case ScriptEvent_Message() when message != null:
return message(_that.machine,_that.op,_that.header,_that.data);case ScriptEvent_Ended() when ended != null:
return ended(_that.machine);case ScriptEvent_Refused() when refused != null:
return refused(_that.machine,_that.reason);case ScriptEvent_Reconnecting() when reconnecting != null:
return reconnecting();case ScriptEvent_OwnerSeen() when ownerSeen != null:
return ownerSeen(_that.email,_that.key);case ScriptEvent_ListSeen() when listSeen != null:
return listSeen(_that.fleet,_that.number);case _:
  return null;

}
}

}

/// @nodoc


class ScriptEvent_Machines extends ScriptEvent {
  const ScriptEvent_Machines({required  List<Machine> machines}): _machines = machines,super._();
  

 final  List<Machine> _machines;
 List<Machine> get machines {
  if (_machines is EqualUnmodifiableListView) return _machines;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_machines);
}


/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_MachinesCopyWith<ScriptEvent_Machines> get copyWith => _$ScriptEvent_MachinesCopyWithImpl<ScriptEvent_Machines>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Machines&&const DeepCollectionEquality().equals(other.machines, _machines));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_machines));
}

@override
String toString() {
    return 'ScriptEvent.machines(machines: $machines)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_MachinesCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_MachinesCopyWith(ScriptEvent_Machines value, $Res Function(ScriptEvent_Machines) _then) = _$ScriptEvent_MachinesCopyWithImpl;
@useResult
$Res call({
 List<Machine> machines
});




}
/// @nodoc
class _$ScriptEvent_MachinesCopyWithImpl<$Res>
    implements $ScriptEvent_MachinesCopyWith<$Res> {
  _$ScriptEvent_MachinesCopyWithImpl(this._self, this._then);

  final ScriptEvent_Machines _self;
  final $Res Function(ScriptEvent_Machines) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machines = null,}) {
  return _then(ScriptEvent_Machines(
machines: null == machines ? _self._machines : machines // ignore: cast_nullable_to_non_nullable
as List<Machine>,
  ));
}


}

/// @nodoc


class ScriptEvent_Ready extends ScriptEvent {
  const ScriptEvent_Ready({required this.machine}): super._();
  

 final  String machine;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_ReadyCopyWith<ScriptEvent_Ready> get copyWith => _$ScriptEvent_ReadyCopyWithImpl<ScriptEvent_Ready>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Ready&&(identical(other.machine, machine) || other.machine == machine));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine);
}

@override
String toString() {
    return 'ScriptEvent.ready(machine: $machine)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_ReadyCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_ReadyCopyWith(ScriptEvent_Ready value, $Res Function(ScriptEvent_Ready) _then) = _$ScriptEvent_ReadyCopyWithImpl;
@useResult
$Res call({
 String machine
});




}
/// @nodoc
class _$ScriptEvent_ReadyCopyWithImpl<$Res>
    implements $ScriptEvent_ReadyCopyWith<$Res> {
  _$ScriptEvent_ReadyCopyWithImpl(this._self, this._then);

  final ScriptEvent_Ready _self;
  final $Res Function(ScriptEvent_Ready) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,}) {
  return _then(ScriptEvent_Ready(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class ScriptEvent_Elevated extends ScriptEvent {
  const ScriptEvent_Elevated({required this.machine, required this.elevated}): super._();
  

 final  String machine;
 final  bool elevated;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_ElevatedCopyWith<ScriptEvent_Elevated> get copyWith => _$ScriptEvent_ElevatedCopyWithImpl<ScriptEvent_Elevated>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Elevated&&(identical(other.machine, machine) || other.machine == machine)&&(identical(other.elevated, elevated) || other.elevated == elevated));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine,elevated);
}

@override
String toString() {
    return 'ScriptEvent.elevated(machine: $machine, elevated: $elevated)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_ElevatedCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_ElevatedCopyWith(ScriptEvent_Elevated value, $Res Function(ScriptEvent_Elevated) _then) = _$ScriptEvent_ElevatedCopyWithImpl;
@useResult
$Res call({
 String machine, bool elevated
});




}
/// @nodoc
class _$ScriptEvent_ElevatedCopyWithImpl<$Res>
    implements $ScriptEvent_ElevatedCopyWith<$Res> {
  _$ScriptEvent_ElevatedCopyWithImpl(this._self, this._then);

  final ScriptEvent_Elevated _self;
  final $Res Function(ScriptEvent_Elevated) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,Object? elevated = null,}) {
  return _then(ScriptEvent_Elevated(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,elevated: null == elevated ? _self.elevated : elevated // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ScriptEvent_Message extends ScriptEvent {
  const ScriptEvent_Message({required this.machine, required this.op, required this.header, required this.data}): super._();
  

 final  String machine;
 final  int op;
 final  String header;
 final  Uint8List data;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_MessageCopyWith<ScriptEvent_Message> get copyWith => _$ScriptEvent_MessageCopyWithImpl<ScriptEvent_Message>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Message&&(identical(other.machine, machine) || other.machine == machine)&&(identical(other.op, op) || other.op == op)&&(identical(other.header, header) || other.header == header)&&const DeepCollectionEquality().equals(other.data, data));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine,op,header,const DeepCollectionEquality().hash(data));
}

@override
String toString() {
    return 'ScriptEvent.message(machine: $machine, op: $op, header: $header, data: $data)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_MessageCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_MessageCopyWith(ScriptEvent_Message value, $Res Function(ScriptEvent_Message) _then) = _$ScriptEvent_MessageCopyWithImpl;
@useResult
$Res call({
 String machine, int op, String header, Uint8List data
});




}
/// @nodoc
class _$ScriptEvent_MessageCopyWithImpl<$Res>
    implements $ScriptEvent_MessageCopyWith<$Res> {
  _$ScriptEvent_MessageCopyWithImpl(this._self, this._then);

  final ScriptEvent_Message _self;
  final $Res Function(ScriptEvent_Message) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,Object? op = null,Object? header = null,Object? data = null,}) {
  return _then(ScriptEvent_Message(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,op: null == op ? _self.op : op // ignore: cast_nullable_to_non_nullable
as int,header: null == header ? _self.header : header // ignore: cast_nullable_to_non_nullable
as String,data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as Uint8List,
  ));
}


}

/// @nodoc


class ScriptEvent_Ended extends ScriptEvent {
  const ScriptEvent_Ended({required this.machine}): super._();
  

 final  String machine;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_EndedCopyWith<ScriptEvent_Ended> get copyWith => _$ScriptEvent_EndedCopyWithImpl<ScriptEvent_Ended>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Ended&&(identical(other.machine, machine) || other.machine == machine));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine);
}

@override
String toString() {
    return 'ScriptEvent.ended(machine: $machine)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_EndedCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_EndedCopyWith(ScriptEvent_Ended value, $Res Function(ScriptEvent_Ended) _then) = _$ScriptEvent_EndedCopyWithImpl;
@useResult
$Res call({
 String machine
});




}
/// @nodoc
class _$ScriptEvent_EndedCopyWithImpl<$Res>
    implements $ScriptEvent_EndedCopyWith<$Res> {
  _$ScriptEvent_EndedCopyWithImpl(this._self, this._then);

  final ScriptEvent_Ended _self;
  final $Res Function(ScriptEvent_Ended) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,}) {
  return _then(ScriptEvent_Ended(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class ScriptEvent_Refused extends ScriptEvent {
  const ScriptEvent_Refused({required this.machine, this.reason}): super._();
  

 final  String machine;
 final  String? reason;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_RefusedCopyWith<ScriptEvent_Refused> get copyWith => _$ScriptEvent_RefusedCopyWithImpl<ScriptEvent_Refused>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Refused&&(identical(other.machine, machine) || other.machine == machine)&&(identical(other.reason, reason) || other.reason == reason));
}


@override
int get hashCode {
    return Object.hash(runtimeType,machine,reason);
}

@override
String toString() {
    return 'ScriptEvent.refused(machine: $machine, reason: $reason)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_RefusedCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_RefusedCopyWith(ScriptEvent_Refused value, $Res Function(ScriptEvent_Refused) _then) = _$ScriptEvent_RefusedCopyWithImpl;
@useResult
$Res call({
 String machine, String? reason
});




}
/// @nodoc
class _$ScriptEvent_RefusedCopyWithImpl<$Res>
    implements $ScriptEvent_RefusedCopyWith<$Res> {
  _$ScriptEvent_RefusedCopyWithImpl(this._self, this._then);

  final ScriptEvent_Refused _self;
  final $Res Function(ScriptEvent_Refused) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? machine = null,Object? reason = freezed,}) {
  return _then(ScriptEvent_Refused(
machine: null == machine ? _self.machine : machine // ignore: cast_nullable_to_non_nullable
as String,reason: freezed == reason ? _self.reason : reason // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class ScriptEvent_Reconnecting extends ScriptEvent {
  const ScriptEvent_Reconnecting(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_Reconnecting);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'ScriptEvent.reconnecting()';
}


}




/// @nodoc


class ScriptEvent_OwnerSeen extends ScriptEvent {
  const ScriptEvent_OwnerSeen({required this.email, required this.key}): super._();
  

 final  String email;
 final  String key;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_OwnerSeenCopyWith<ScriptEvent_OwnerSeen> get copyWith => _$ScriptEvent_OwnerSeenCopyWithImpl<ScriptEvent_OwnerSeen>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_OwnerSeen&&(identical(other.email, email) || other.email == email)&&(identical(other.key, key) || other.key == key));
}


@override
int get hashCode {
    return Object.hash(runtimeType,email,key);
}

@override
String toString() {
    return 'ScriptEvent.ownerSeen(email: $email, key: $key)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_OwnerSeenCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_OwnerSeenCopyWith(ScriptEvent_OwnerSeen value, $Res Function(ScriptEvent_OwnerSeen) _then) = _$ScriptEvent_OwnerSeenCopyWithImpl;
@useResult
$Res call({
 String email, String key
});




}
/// @nodoc
class _$ScriptEvent_OwnerSeenCopyWithImpl<$Res>
    implements $ScriptEvent_OwnerSeenCopyWith<$Res> {
  _$ScriptEvent_OwnerSeenCopyWithImpl(this._self, this._then);

  final ScriptEvent_OwnerSeen _self;
  final $Res Function(ScriptEvent_OwnerSeen) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? email = null,Object? key = null,}) {
  return _then(ScriptEvent_OwnerSeen(
email: null == email ? _self.email : email // ignore: cast_nullable_to_non_nullable
as String,key: null == key ? _self.key : key // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class ScriptEvent_ListSeen extends ScriptEvent {
  const ScriptEvent_ListSeen({required this.fleet, required this.number}): super._();
  

 final  String fleet;
 final  PlatformInt64 number;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ScriptEvent_ListSeenCopyWith<ScriptEvent_ListSeen> get copyWith => _$ScriptEvent_ListSeenCopyWithImpl<ScriptEvent_ListSeen>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ScriptEvent_ListSeen&&(identical(other.fleet, fleet) || other.fleet == fleet)&&(identical(other.number, number) || other.number == number));
}


@override
int get hashCode {
    return Object.hash(runtimeType,fleet,number);
}

@override
String toString() {
    return 'ScriptEvent.listSeen(fleet: $fleet, number: $number)';
}


}

/// @nodoc
abstract mixin class $ScriptEvent_ListSeenCopyWith<$Res> implements $ScriptEventCopyWith<$Res> {
  factory $ScriptEvent_ListSeenCopyWith(ScriptEvent_ListSeen value, $Res Function(ScriptEvent_ListSeen) _then) = _$ScriptEvent_ListSeenCopyWithImpl;
@useResult
$Res call({
 String fleet, PlatformInt64 number
});




}
/// @nodoc
class _$ScriptEvent_ListSeenCopyWithImpl<$Res>
    implements $ScriptEvent_ListSeenCopyWith<$Res> {
  _$ScriptEvent_ListSeenCopyWithImpl(this._self, this._then);

  final ScriptEvent_ListSeen _self;
  final $Res Function(ScriptEvent_ListSeen) _then;

/// Create a copy of ScriptEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? fleet = null,Object? number = null,}) {
  return _then(ScriptEvent_ListSeen(
fleet: null == fleet ? _self.fleet : fleet // ignore: cast_nullable_to_non_nullable
as String,number: null == number ? _self.number : number // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

// dart format on
