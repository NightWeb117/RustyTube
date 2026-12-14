// The "python" program inside RustyTube for Meta Quest. Android apps can't ship a plain
// python program, so this tiny one starts Python (libpython3.x.so, from python.org's
// official Android build) with the same arguments. Built by build-apk.sh.
//
// Built a second time with -DYTDLP as libytdlp.so: the "yt-dlp" program, which runs
// "python -m yt_dlp --js-runtimes quickjs:<this folder>/libqjs.so ARGS". The video
// player (mpv) runs that one itself to find a video's stream.
#include <Python.h>
#include <libgen.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
#ifdef YTDLP
    char self[4096];
    ssize_t n = readlink("/proc/self/exe", self, sizeof self - 1);
    if (n <= 0) return 127;
    self[n] = 0;
    static char qjs[4200];
    snprintf(qjs, sizeof qjs, "quickjs:%s/libqjs.so", dirname(self));
    char **args = calloc(argc + 5, sizeof *args);
    int k = 0;
    args[k++] = argv[0];
    args[k++] = "-m";
    args[k++] = "yt_dlp";
    args[k++] = "--js-runtimes";
    args[k++] = qjs;
    for (int i = 1; i < argc; i++) args[k++] = argv[i];
    args[k] = NULL;
    return Py_BytesMain(k, args);
#else
    return Py_BytesMain(argc, argv);
#endif
}
