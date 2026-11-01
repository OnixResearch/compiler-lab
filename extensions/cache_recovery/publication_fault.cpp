#include <cerrno>
#include <filesystem>
#include <system_error>

extern "C" int fault_rename(const char *source, const char *target);

static void fault_filesystem_rename(const std::filesystem::path &source,
                                    const std::filesystem::path &target,
                                    std::error_code *error)
{
    if (fault_rename(source.c_str(), target.c_str()) == 0) {
        if (error) error->clear();
        return;
    }
    const std::error_code failure(errno, std::generic_category());
    if (error) {
        *error = failure;
    } else {
        throw std::filesystem::filesystem_error("rename", source, target, failure);
    }
}

__attribute__((used)) static struct {
    const void *replacement;
    const void *original;
} interpose_filesystem_rename __attribute__((section("__DATA,__interpose"))) = {
    reinterpret_cast<const void *>(&fault_filesystem_rename),
    reinterpret_cast<const void *>(&std::filesystem::__rename)
};
