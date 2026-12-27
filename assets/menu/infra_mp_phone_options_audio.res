#base "bases/infra_phone.res"
#base "bases/infra_options_menu_audio_list.res"

"infra_mp_phone_options_audio.res"
{
	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"0"
		"ypos"				"64"
		"zpos"				"1"
		"wide"				"450"
		"tall"				"686"

		"shortlabels"		"1"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"0"
			"ypos"				"0"
			"zpos"				"0"
			"wide"				"440" // 20 padding for scrollbar
			"tall"				"686"

			"slider_voicevolume"
			{
				"ControlName"		"CINFRAOptionsMenuSlider"
				"labelText"			"Voice Chat Volume"
				"labelTextShort"	"Voice"
				"scale"				"0.1"
				"listposition"		"2"
			}

			"slider_radiovolume"
			{
				"ControlName"		"CINFRAOptionsMenuSlider"
				"labelText"			"Radio Volume"
				"labelTextShort"	"Radio"
				"scale"				"0.1"
				"listposition"		"3"
			}

			"spacer_sliders"
			{
				"listposition"		"4"
			}

			"button_soundquality"
			{
				"listposition"		"5"
			}

			"button_speakers"
			{
				"listposition"		"6"
			}

			"button_microphone"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"Microphone"
				"labelTextShort"	"Mic"
				"command"			"cycle microphone"
				"listposition"		"7"
			}

			// The game's own list follows three places further down.
			"spacer_captions"
			{
				"listposition"		"8"
			}

			"button_captions"
			{
				"listposition"		"9"
			}

			"spacer_buttons"
			{
				"listposition"		"10"
			}

			"apply_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Apply"
				"command"			"apply"
				"listposition"		"100"
			}

			"back_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Back"
				"command"			"switchscreen scripts/screens/infra_phone_options.res"
				"listposition"		"101"
			}
		}
	}
}
