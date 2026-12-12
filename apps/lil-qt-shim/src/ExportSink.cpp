#include "lilshim/ExportSink.h"

#include <atomic>

namespace {
std::atomic<lilshim::ExportSink> s_sink{nullptr};
} // namespace

namespace lilshim {

void setExportSink(ExportSink sink)
{
    s_sink.store(sink);
}

ExportSink exportSink()
{
    return s_sink.load();
}

} // namespace lilshim
