#ifndef RUNNER_VIDEO_TEXTURE_H_
#define RUNNER_VIDEO_TEXTURE_H_

#include <flutter_linux/flutter_linux.h>

// Shows the decoder's pictures (app/rust/src/video/linux.rs) as a texture,
// which Dart gets from the "hawk/video" channel. Lasts as long as the view.
void video_texture_register(FlView* view);

#endif  // RUNNER_VIDEO_TEXTURE_H_
