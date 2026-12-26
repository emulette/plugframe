#include "PF_AAX_GUI.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

#include "AAX_CEffectParameters.h"
#include "AAX_IEffectParameters.h"
#include "AAX_IViewContainer.h"
#include "PF_AAX_Config.h"
#include "PF_AAX_Ids.h"

namespace
{

/// The kind of view the editor opens in.
#if defined(_WIN32)
const AAX_EViewContainer_Type cPF_ViewType = AAX_eViewContainer_Type_HWND;
#else
const AAX_EViewContainer_Type cPF_ViewType = AAX_eViewContainer_Type_NSView;
#endif

/// Whether a host's scale is one to draw at.
bool IsScale(float scale)
{
	return std::isfinite(scale) && scale > 0.0f;
}

/// The host's id of the parameter at index, the host's own bypass coming after the plugin's parameters; id holds it.
AAX_CParamID IdOf(const PfPlugin* plugin, uint32_t index, std::array<char, cPF_TextBytes>& id)
{
	id[0] = 0;
	if (index < plugframe_parameter_count(plugin))
		plugframe_parameter_label(plugin, index, PF_LABEL_ID, id.data(), id.size());
	return id[0] ? id.data() : cDefaultMasterBypassID;
}

/// The keys held, without the buttons, which the host does not say.
uint32_t KeysHeld(AAX_IViewContainer& container)
{
	uint32_t modifiers = 0;
	return container.GetModifiers(&modifiers) == AAX_SUCCESS ? modifiers : 0;
}

/// Offers the host the mouse on the control of parameters, as PF_AAX_GUI::Mouse does; returns whether it took it.
bool MouseOnSeveral(AAX_IViewContainer& container, const std::vector<AAX_CParamID>& parameters, uint32_t phase,
                    uint32_t modifiers)
{
	const auto count = static_cast<uint32_t>(parameters.size());
	switch (phase)
	{
	case PF_MOUSE_PRESS:
		return container.HandleMultipleParametersMouseDown(parameters.data(), count, modifiers) == AAX_SUCCESS;
	case PF_MOUSE_DRAG:
		return container.HandleMultipleParametersMouseDrag(parameters.data(), count, modifiers) == AAX_SUCCESS;
	case PF_MOUSE_RELEASE:
		return container.HandleMultipleParametersMouseUp(parameters.data(), count, modifiers) == AAX_SUCCESS;
	default:
		return false;
	}
}

} // namespace

AAX_IEffectGUI* AAX_CALLBACK PF_AAX_GUI::Create()
{
	return new PF_AAX_GUI();
}

PF_AAX_GUI::PF_AAX_GUI()
	: mEditor(nullptr)
	, mScale(1.0)
	, mHovered(PF_NO_PARAMETER)
{
}

PF_AAX_GUI::~PF_AAX_GUI()
{
	DeleteViewContainer();
}

const PfPlugin* PF_AAX_GUI::Plugin() const
{
	return PF_AAX_PluginOf(GetEffectParameters());
}

AAX_Point PF_AAX_GUI::ToPoint(PfSize size) const
{
	double width = size.width * mScale;
	double height = size.height * mScale;
#if defined(_WIN32)
	// Whole pixels, as the editor's window has.
	width = std::round(width);
	height = std::round(height);
#endif
	// Height first.
	return AAX_Point(static_cast<float>(height), static_cast<float>(width));
}

AAX_Result PF_AAX_GUI::GetViewSize(AAX_Point* oViewSize) const
{
	// The host may ask while the editor opens, within a resize it requests then, where the instance is not to be asked.
	if (mSize)
	{
		*oViewSize = ToPoint(*mSize);
		return AAX_SUCCESS;
	}
	const PfPlugin* const plugin = Plugin();
	if (!plugin)
		return AAX_ERROR_NULL_OBJECT;
	*oViewSize = ToPoint(plugframe_editor_size(plugin));
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_GUI::GetMinimumViewSize(AAX_Point* oMinimumViewSize) const
{
	const PfPlugin* const plugin = Plugin();
	if (!plugin)
		return AAX_ERROR_NULL_OBJECT;
	// While the editor opens, the instance is not to be asked, as for the view's size.
	const PfSize least = mLeastSize ? *mLeastSize : plugframe_editor_least_size(plugin);
	if (least.width <= 0 || least.height <= 0)
		return GetViewSize(oMinimumViewSize);
	*oMinimumViewSize = ToPoint(least);
	return AAX_SUCCESS;
}

void PF_AAX_GUI::CreateViewContents()
{
	// The editor's contents are made when it opens in a view container.
}

void PF_AAX_GUI::CreateViewContainer()
{
	if (mEditor || GetViewContainerType() != cPF_ViewType)
		return;
	void* const parent = GetViewContainerPtr();
	const PfPlugin* const plugin = Plugin();
	if (!parent || !plugin)
		return;
	// Before the editor opens, as it may ask for a size within. A host before the scale was added says none.
	float scale = 0.0f;
	const bool scaled = GetViewContainer()->GetScalingFactor(&scale) == AAX_SUCCESS && IsScale(scale);
	mScale = scaled ? scale : 1.0;
	mSize = plugframe_editor_size(plugin);
	mLeastSize = plugframe_editor_least_size(plugin);
	const PfEditorHost host{ this, &PF_AAX_GUI::Resize, &PF_AAX_GUI::Mouse, &PF_AAX_GUI::Hover };
	mEditor = plugframe_editor_open(plugin, parent, host);
	mLeastSize.reset();
	if (!mEditor)
	{
		mSize.reset();
		return;
	}
	if (scaled)
		plugframe_editor_set_scale(mEditor, mScale);
	AAX_Point size = ToPoint(*mSize);
	GetViewContainer()->SetViewSize(size);
}

AAX_Result PF_AAX_GUI::UpdateScalingFactor(IACFUnknown* /*inViewContainer*/, float inScalingFactor)
{
	if (!IsScale(inScalingFactor))
		return AAX_ERROR_INVALID_ARGUMENT;
	mScale = inScalingFactor;
	AAX_IViewContainer* const container = GetViewContainer();
	// An editor that opens later asks for the scale itself.
	if (!mEditor || !mSize || !container)
		return AAX_SUCCESS;
	plugframe_editor_set_scale(mEditor, mScale);
	AAX_Point size = ToPoint(*mSize);
	return container->SetViewSize(size);
}

AAX_Result PF_AAX_GUI::GetCustomLabel(AAX_EPlugInStrings iSelector, AAX_IString* oString) const
{
	const char* label = "";
	switch (iSelector)
	{
	case AAX_ePlugInStrings_Analysis:
		label = cPF_AnalyzeLabel;
		break;
	case AAX_ePlugInStrings_Process:
		label = cPF_RenderLabel;
		break;
	case AAX_ePlugInStrings_ClipNameSuffix:
		label = cPF_ClipSuffix;
		break;
	default:
		break;
	}
	// The host's own stays for a text the manifest does not give.
	if (!label[0] || !oString)
		return AAX_CEffectGUI::GetCustomLabel(iSelector, oString);
	oString->Set(label);
	return AAX_SUCCESS;
}

void PF_AAX_GUI::DeleteViewContainer()
{
	if (!mEditor)
		return;
	plugframe_editor_close(mEditor);
	mEditor = nullptr;
	mSize.reset();
}

bool PF_AAX_GUI::Resize(void* context, PfSize size)
{
	auto* const gui = static_cast<PF_AAX_GUI*>(context);
	AAX_IViewContainer* const container = gui->GetViewContainer();
	if (!container)
		return false;
	// The host may ask for the view's size while resizing.
	const std::optional<PfSize> previous = gui->mSize;
	gui->mSize = size;
	AAX_Point point = gui->ToPoint(size);
	if (container->SetViewSize(point) == AAX_SUCCESS)
		return true;
	gui->mSize = previous;
	return false;
}

bool PF_AAX_GUI::Mouse(void* context, const uint32_t* indices, uint32_t count, uint32_t phase, bool secondary)
{
	auto* const gui = static_cast<PF_AAX_GUI*>(context);
	AAX_IViewContainer* const container = gui->GetViewContainer();
	const PfPlugin* const plugin = gui->Plugin();
	if (!container || !plugin || count == 0)
		return false;
	uint32_t modifiers = KeysHeld(*container);
	if (secondary)
		modifiers |= AAX_eModifiers_SecondaryButton;
	if (count > 1)
	{
		// No more than there are, the host's own bypass among them.
		const size_t several = std::min<size_t>(count, size_t{ plugframe_parameter_count(plugin) } + 1);
		std::vector<std::array<char, cPF_TextBytes>> ids(several);
		std::vector<AAX_CParamID> parameters(several);
		for (size_t each = 0; each < several; ++each)
			parameters[each] = IdOf(plugin, indices[each], ids[each]);
		return MouseOnSeveral(*container, parameters, phase, modifiers);
	}
	std::array<char, cPF_TextBytes> id{};
	const AAX_CParamID parameter = IdOf(plugin, indices[0], id);
	switch (phase)
	{
	case PF_MOUSE_PRESS:
		return container->HandleParameterMouseDown(parameter, modifiers) == AAX_SUCCESS;
	case PF_MOUSE_DRAG:
		return container->HandleParameterMouseDrag(parameter, modifiers) == AAX_SUCCESS;
	case PF_MOUSE_RELEASE:
		return container->HandleParameterMouseUp(parameter, modifiers) == AAX_SUCCESS;
	default:
		return false;
	}
}

void PF_AAX_GUI::Hover(void* context, uint32_t index)
{
	auto* const gui = static_cast<PF_AAX_GUI*>(context);
	const uint32_t left = gui->mHovered;
	gui->mHovered = index;
	AAX_IViewContainer* const container = gui->GetViewContainer();
	const PfPlugin* const plugin = gui->Plugin();
	if (!container || !plugin || index == left)
		return;
	const uint32_t modifiers = KeysHeld(*container);
	std::array<char, cPF_TextBytes> id{};
	if (left != PF_NO_PARAMETER)
		container->HandleParameterMouseExit(IdOf(plugin, left, id), modifiers);
	if (index != PF_NO_PARAMETER)
		container->HandleParameterMouseEnter(IdOf(plugin, index, id), modifiers);
}
