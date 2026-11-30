#include "PF_AAX_GUI.h"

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
	, mSize{ 0.0, 0.0 }
{
}

PF_AAX_GUI::~PF_AAX_GUI()
{
	DeleteViewContainer();
}

const PfPlugin* PF_AAX_GUI::Plugin() const
{
	const AAX_IEffectParameters* const parameters = GetEffectParameters();
	if (!parameters)
		return nullptr;
	PfPlugin* plugin = nullptr;
	uint32_t written = 0;
	if (parameters->GetCustomData(cPF_PluginDataID, sizeof(plugin), &plugin, &written) != AAX_SUCCESS ||
	    written != sizeof(plugin))
		return nullptr;
	return plugin;
}

AAX_Result PF_AAX_GUI::GetViewSize(AAX_Point* oViewSize) const
{
	if (mEditor)
	{
		*oViewSize = ToPoint(mSize);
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
	mEditor = plugframe_editor_open(plugin, parent, PfResizer{ this, &PF_AAX_GUI::Resize });
	if (mEditor)
	{
		AAX_Point size = ToPoint(mSize);
		GetViewContainer()->SetViewSize(size);
	}
}

void PF_AAX_GUI::DeleteViewContainer()
{
	if (!mEditor)
		return;
	plugframe_editor_close(mEditor);
	mEditor = nullptr;
}

bool PF_AAX_GUI::Resize(void* context, PfSize size)
{
	auto* const gui = static_cast<PF_AAX_GUI*>(context);
	AAX_IViewContainer* const container = gui->GetViewContainer();
	if (!container)
		return false;
	// The host may ask for the view's size while resizing.
	const PfSize previous = gui->mSize;
	gui->mSize = size;
	AAX_Point point = ToPoint(size);
	if (container->SetViewSize(point) == AAX_SUCCESS)
		return true;
	gui->mSize = previous;
	return false;
}
