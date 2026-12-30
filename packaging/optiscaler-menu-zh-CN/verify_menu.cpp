// Run against the same ImGui objects and font data linked into the localized DLL.
#include <imgui/imgui.h>
#include <imgui/imgui_internal.h>
#include <menu/MenuZh.h>
#include <menu/MenuZhFont.h>
#if __has_include(<hooks/GameDlssgFrameLimit.h>)
#include <hooks/GameDlssgFrameLimit.h>
#endif
#if __has_include(<framegen/dlssg/AmpereInternalPolicy.h>)
#include <menu/MfgSectionPolicy.h>
#include <framegen/dlssg/AmpereMfgStatusText.h>
#endif
#if __has_include(<dlssnr/DlssNr_FinishedSize.h>)
#include <dlssnr/DlssNr_FinishedSize.h>
#endif
#include <cstdio>
#include <cstring>
#include <string>

int main()
{
#if __has_include(<framegen/dlssg/AmpereInternalPolicy.h>)
    using Arch = MfgSectionPolicy::NvArch;
    for (const auto arch : {Arch::Turing, Arch::Ampere, Arch::Ada, Arch::Unknown, Arch::Other, Arch::None})
    {
        MfgSectionPolicy::Inputs in{};
        in.startupArch = arch;
        const auto view = MfgSectionPolicy::Resolve(in);
        const auto translated = MenuZh::Find(view.autoLabel);
        if (translated.empty() || !translated.starts_with("自动")
            || (arch == Arch::Ada && translated.find("RTX 40") == std::string_view::npos)
            || ((arch == Arch::Turing || arch == Arch::Ampere) && translated.find("20 / 30") == std::string_view::npos)
            || (view.locked && MenuZh::Find(view.lockReason).empty()))
            return 21;
        in.configuredEnabled = true;
        in.configuredChoice = arch == Arch::Ada ? MfgSectionPolicy::Choice::TuringAmpere
                                                : MfgSectionPolicy::Choice::Ada;
        const auto note = MfgSectionPolicy::Resolve(in).choiceNote;
        if (!note.empty() && MenuZh::Find(note).empty())
            return 22;
    }
    AmpereMfgLoader::Status sample;
    sample.DllLoaded = true;
    sample.ModName = "0.4.3-bugfix2";
    if (!AmpereMfgStatusText::HeadlineText(sample, true).ends_with("已启动 (0.4.3-bugfix2)")
        || AmpereMfgStatusText::HeadlineText(sample).find("running") == std::string::npos
        || !AmpereMfgStatusText::DriverFloorText(57302, true).starts_with("当前 NVIDIA 驱动 573.02")
        || AmpereMfgStatusText::DetailsText(sample, "dxgi", true).find("加载方式：dxgi") == std::string::npos
        || MenuZh::Find(AmpereMfgStatusText::AccelerationUnavailableReason(sample, true)).empty())
        return 23;
    sample.ErrorMessage = "E42";
    if (!AmpereMfgStatusText::HeadlineText(sample, true).ends_with("错误信息：E42"))
        return 24;
#endif
    ImGui::CreateContext();
    auto& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    io.BackendFlags |= ImGuiBackendFlags_RendererHasTextures;
    io.DisplaySize = {800, 600};
    io.DeltaTime = 1.0f / 60.0f;
    auto* font = io.Fonts->AddFontDefault();
    ImFontConfig cjk;
    cjk.MergeMode = true;
    cjk.FontDataOwnedByAtlas = false;
    io.Fonts->AddFontFromMemoryTTF(const_cast<unsigned char*>(kMenuFont), sizeof(kMenuFont), 16, &cjk, kMenuGlyphs);
    int width{}, height{};

    bool enabled = false;
    int passes = 2;
    ImGuiID checkboxId = 0;
    ImVec2 click{}, slider{};
    std::string rendered;
    for (int frame = 0; frame < 7; ++frame)
    {
        if (frame == 2 || frame == 4)
        {
            const ImVec2 pos = frame == 2 ? click : slider;
            io.AddMousePosEvent(pos.x, pos.y);
            io.AddMouseButtonEvent(0, true);
        }
        if (frame == 3 || frame == 5)
            io.AddMouseButtonEvent(0, false);
        ImGui::NewFrame();
        if (frame == 0)
            for (auto range = kMenuGlyphs; *range; range += 2)
                for (unsigned cp = range[0]; cp <= range[1]; ++cp)
                    if (!font->GetFontBaked(16)->FindGlyphNoFallback(static_cast<ImWchar>(cp)))
                        return 2;
        ImGui::SetNextWindowPos({0, 0});
        ImGui::SetNextWindowSize({600, 360});
        ImGui::Begin("OptiScaler");
        ImGui::LogToBuffer();
        const char* label = "Enable Neural Rendering##test-nr";
        const auto expected = ImGui::GetID(label);
        ImGui::Checkbox(label, &enabled);
        if (ImGui::GetItemID() != expected || (checkboxId && expected != checkboxId))
            return 3;
        checkboxId = expected;
        click = ImGui::GetItemRectMin();
        click.x += 8;
        click.y += 8;
        ImGui::SetNextItemWidth(180);
        ImGui::SliderInt("Model passes", &passes, 1, 10);
        slider = ImGui::GetItemRectMin();
        slider.x += 155;
        slider.y += 8;
        ImGui::Text("Denoise first: %s", "TEST");
#if __has_include(<framegen/dlssg/AmpereInternalPolicy.h>)
        const auto limit = GameDlssgFrameLimit::NoteText({3, 5}, GameDlssgFrameLimit::NoteLanguage::SimplifiedChinese);
        if (limit.find("最高支持 4X") == std::string::npos || limit.find("当前解锁器支持 6X") == std::string::npos)
            return 20;
        ImGui::Text("Internal mode sets up frame generation by itself. Save Settings and restart.");
        ImGui::Text("Set up by Internal mode. Input: %s%s. Output: DLSS-G.", "游戏内的 FSR 3.1 帧生成", "（来自 INI 的 FGInput）");
        ImGui::Text("Upscaler input chosen. Save Settings and restart to apply this change.");
        const char* fallback = "Use upscaler input (restart)##ampereInternal";
        const auto fallbackId = ImGui::GetID(fallback);
        ImGui::Button(fallback);
        const char* translated = fallback;
        const char* end = nullptr;
        MenuZh::Visible(translated, end, true);
        if (ImGui::GetItemID() != fallbackId || !end || std::string_view(translated, end - translated) != "改用超分辨率输入（需重启）"
            || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "内部模式会自动配置帧生成")
            || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "游戏内的 FSR 3.1 帧生成（来自 INI 的 FGInput），输出为 DLSS-G。")
            || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "已选择超分辨率输入"))
            return 19;
#endif
#if __has_include(<dlssnr/DlssNr_FinishedSize.h>)
        ImGui::Text("Waiting for a compatible upscaler input.\n"
                    "If the game options offer it, select\n"
                    "%s, then load a save to activate it.\n"
                    "Some games need an upscaler mod.", "XeSS");
        if (!std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "正在等待兼容的超分输入")
            || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "XeSS，然后进入游戏")
            || MenuZh::Find("Check game compatibility and setup") != "查看游戏兼容性与设置方法")
            return 11;
        ImGui::Text("In-Game Multiplier: %dX (Active)", 4);
        if (MenuZh::Find("Not available: HUDFix does not run on DirectX 11 games.").empty()
            || MenuZh::Find("Mod Debug HUD").empty()
            || MenuZh::Find("Force UI Recomposition").empty()
            || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "游戏内倍率 4X（已生效）"))
            return 12;
        const auto sizes = DlssNr::FinishedSize::SkippedMessage({1440, 1080}, {2560, 1440});
        ImGui::TextWrapped("%s", sizes.c_str());
        ImGui::TextWrapped("%s", "Applying NR to the finished picture.");
        const std::string log = ImGui::GetCurrentContext()->LogBuffer.c_str();
        if (log.find("超分输出为 1440x1080，最终画面为 2560x1440") == std::string::npos ||
            log.find("正在对最终画面应用神经渲染") == std::string::npos)
            return 10;
#endif
        if (!MenuZh::Find("Pass borrowing").empty())
        {
            ImGui::TextWrapped("Inherits pass 1: %.0f%% model resolution, peripheral compression %s.", 75.0, "已关闭");
            if (MenuZh::Find("Pass borrowing") != "复用首轮计算结果"
                || MenuZh::Find("Independent resolution and upscaling") != "单独设置本轮分辨率与超分"
                || MenuZh::Find("Borrow pass 1's transformer") != "复用首轮 Transformer"
                || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "模型分辨率 75%，边缘压缩已关闭"))
                return 8;
        }
        if (!MenuZh::Find("Offered to the game: up to %uX").empty())
        {
            ImGui::TextDisabled("Offered to the game: up to %uX", 4u);
            if (!std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "游戏可选倍率最高为 4X"))
                return 9;
        }
        if (!MenuZh::Find("NR presets and calibration").empty())
        {
            ImGui::Text("Edit pass: pass %u", 2u);
            ImGui::Text("Delete the preset \"%s\"?", "夜色");
            if (MenuZh::Find("Stop and keep best") != "停止并保留最佳结果"
                || MenuZh::Find("Cancel calibration") != "取消并还原"
                || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "当前为第 2 轮")
                || !std::strstr(ImGui::GetCurrentContext()->LogBuffer.c_str(), "删除预设“夜色”？"))
                return 7;
        }
        if (ImGui::CalcTextSize(label, nullptr, true).x != ImGui::CalcTextSize("启用神经渲染").x)
            return 4;
        rendered = ImGui::GetCurrentContext()->LogBuffer.c_str();
        ImGui::LogFinish();
        ImGui::End();
        ImGui::Render();
        auto* atlas = io.Fonts->TexData;
        if (!atlas || !atlas->Pixels || atlas->Width <= 0 || atlas->Height <= 0)
            return 1;
        width = atlas->Width;
        height = atlas->Height;
        atlas->SetTexID(1);
        atlas->SetStatus(ImTextureStatus_OK);
        if (frame && ImGui::GetDrawData()->TotalVtxCount <= 0)
            return 5;
    }
    ImGui::DestroyContext();
    if (!enabled || passes <= 2 || rendered.find("启用神经渲染") == std::string::npos ||
        rendered.find("模型运行次数") == std::string::npos || rendered.find("先降噪：TEST") == std::string::npos)
    {
        std::fprintf(stderr, "checkbox=%d slider=%d labels=%s\n", enabled, passes, rendered.c_str());
        return 6;
    }
    std::printf("PASS: glyph atlas %dx%d, hidden ID stable, checkbox=%d, slider=%d, formatted text rendered\n",
                width, height, enabled, passes);
    return 0;
}
