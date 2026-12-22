#include "PF_AAX_GUI.h"

#include <array>

#include "AAX_CEffectParameters.h"
#include "AAX_IEffectParameters.h"
#include "AAX_IViewContainer.h"
#include "PF_AAX_Ids.h"

namespace
{

/// The kind of view the editor opens in.
#if defined(_WIN32)
const AAX_EViewContainer_Type cPF_ViewType = AAX_eViewContainer_Type_HWND;
#else
const AAX_EViewContainer_Type cPF_ViewType = AAX_eViewContainer_Type_NSView;
#endif

/// size as the host takes it: height first.
AAX_Point ToPoint(PfSize size)
{
	return AAX_Point(static_cast<float>(size.height), static_cast<float>(size.width));
}

} // namespace

AAX_IEffectGUI* AAX_CALLBACK PF_AAX_GUI::Create()
{
	return new PF_AAX_GUI();
}

PF_AAX_GUI::PF_AAX_GUI()
	: mEditor(nullptr)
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
	mSize = plugframe_editor_size(plugin);
	mEditor = plugframe_editor_open(plugin, parent, PfEditorHost{ this, &PF_AAX_GUI::Resize, &PF_AAX_GUI::Mouse });
	if (!mEditor)
	{
		mSize.reset();
		return;
	}
	AAX_Point size = ToPoint(*mSize);
	GetViewContainer()->SetViewSize(size);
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
	AAX_Point point = ToPoint(size);
	if (container->SetViewSize(point) == AAX_SUCCESS)
		return true;
	gui->mSize = previous;
	return false;
}

bool PF_AAX_GUI::Mouse(void* context, uint32_t index, uint32_t phase, bool secondary)
{
	auto* const gui = static_cast<PF_AAX_GUI*>(context);
	AAX_IViewContainer* const container = gui->GetViewContainer();
	const PfPlugin* const plugin = gui->Plugin();
	if (!container || !plugin)
		return false;
	// The host's own bypass, after the plugin's parameters.
	std::array<char, cPF_TextBytes> id{};
	if (index < plugframe_parameter_count(plugin))
		plugframe_parameter_label(plugin, index, PF_LABEL_ID, id.data(), id.size());
	const AAX_CParamID parameter = id[0] ? id.data() : cDefaultMasterBypassID;
	// The keys held, without the button, which the host does not say.
	uint32_t modifiers = 0;
	if (container->GetModifiers(&modifiers) != AAX_SUCCESS)
		modifiers = 0;
	if (secondary)
		modifiers |= AAX_eModifiers_SecondaryButton;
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
