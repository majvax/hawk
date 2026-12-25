#include "video_texture.h"

#include <dlfcn.h>

#include <cstring>

using ListenFunction = void (*)(void (*listener)(void*), void* context);
using PixelsFunction = bool (*)(const uint8_t** data, uint32_t* width,
                                uint32_t* height);

// What Flutter asks, on its raster thread, for the pixels to draw.
struct _VideoTexture {
  FlPixelBufferTexture parent_instance;
  PixelsFunction pixels;
};

G_DECLARE_FINAL_TYPE(VideoTexture, video_texture, HAWK, VIDEO_TEXTURE,
                     FlPixelBufferTexture)
G_DEFINE_TYPE(VideoTexture, video_texture, fl_pixel_buffer_texture_get_type())

static gboolean copy_pixels(FlPixelBufferTexture* texture,
                            const uint8_t** buffer, uint32_t* width,
                            uint32_t* height, GError** error) {
  VideoTexture* self = HAWK_VIDEO_TEXTURE(texture);
  if (!self->pixels || !self->pixels(buffer, width, height)) {
    // Before the first picture.
    static const uint8_t black[] = {0, 0, 0, 255};
    *buffer = black;
    *width = 1;
    *height = 1;
  }
  return TRUE;
}

static void video_texture_class_init(VideoTextureClass* klass) {
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels = copy_pixels;
}

static void video_texture_init(VideoTexture* self) {}

namespace {

struct Video {
  FlTextureRegistrar* registrar;
  FlMethodChannel* channel;
  VideoTexture* texture;
  ListenFunction listen;
};

gboolean mark_available(gpointer data) {
  auto* video = static_cast<Video*>(data);
  fl_texture_registrar_mark_texture_frame_available(video->registrar,
                                                    FL_TEXTURE(video->texture));
  return G_SOURCE_REMOVE;
}

// Called on the decoder's thread; Flutter is told on its own.
void on_picture(void* context) {
  g_main_context_invoke_full(nullptr, G_PRIORITY_HIGH, mark_available, context,
                             nullptr);
}

void on_call(FlMethodChannel*, FlMethodCall* call, gpointer data) {
  auto* video = static_cast<Video*>(data);
  const gchar* method = fl_method_call_get_name(call);
  if (strcmp(method, "texture") == 0) {
    if (video->listen) {
      g_autoptr(FlValue) id =
          fl_value_new_int(fl_texture_get_id(FL_TEXTURE(video->texture)));
      fl_method_call_respond_success(call, id, nullptr);
    } else {
      fl_method_call_respond_error(
          call, "bridge", "libhawk_bridge.so can't be loaded", nullptr, nullptr);
    }
  } else if (strcmp(method, "resize") == 0) {
    // Each picture says its own size.
    fl_method_call_respond_success(call, nullptr, nullptr);
  } else {
    fl_method_call_respond_not_implemented(call, nullptr);
  }
}

void on_view_gone(gpointer data, GObject*) {
  auto* video = static_cast<Video*>(data);
  // Once this returns, on_picture isn't running and won't be called.
  if (video->listen) {
    video->listen(nullptr, nullptr);
  }
  while (g_source_remove_by_user_data(video)) {
  }
  g_object_unref(video->channel);
  g_object_unref(video->texture);
  g_object_unref(video->registrar);
  delete video;
}

}  // namespace

void video_texture_register(FlView* view) {
  g_autoptr(FlPluginRegistrar) plugin =
      fl_plugin_registry_get_registrar_for_plugin(FL_PLUGIN_REGISTRY(view),
                                                  "HawkVideo");
  auto* video = new Video();
  video->registrar = FL_TEXTURE_REGISTRAR(
      g_object_ref(fl_plugin_registrar_get_texture_registrar(plugin)));
  video->texture =
      HAWK_VIDEO_TEXTURE(g_object_new(video_texture_get_type(), nullptr));

  // The same library Dart opens. It stays loaded as long as the app runs.
  if (void* bridge = dlopen("libhawk_bridge.so", RTLD_LAZY | RTLD_LOCAL)) {
    video->listen =
        reinterpret_cast<ListenFunction>(dlsym(bridge, "hawk_video_listen"));
    video->texture->pixels =
        reinterpret_cast<PixelsFunction>(dlsym(bridge, "hawk_video_pixels"));
  }
  fl_texture_registrar_register_texture(video->registrar,
                                        FL_TEXTURE(video->texture));

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  video->channel =
      fl_method_channel_new(fl_plugin_registrar_get_messenger(plugin),
                            "hawk/video", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(video->channel, on_call, video,
                                            nullptr);
  if (video->listen) {
    video->listen(on_picture, video);
  }
  g_object_weak_ref(G_OBJECT(view), on_view_gone, video);
}
