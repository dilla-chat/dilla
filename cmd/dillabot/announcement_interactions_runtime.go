//go:build linux

package main

import (
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/bot/service"
)

func runtimeInteractionHandlers(overview service.OverviewInteractions, announcements service.AnnouncementInteractions, moderationInteractions service.ModerationInteractions, music *service.MusicInteractions, nativeClient service.WelcomeSettingsNative, providerStatus ...service.MusicProviderStatusInteractions) map[protocol.Operation]service.InteractionHandlerSpec {
	statusRegistered := len(providerStatus) > 0 && providerStatus[0].Authority != nil && providerStatus[0].Snapshot != nil
	overview.SupportsMusicProviderStatus = statusRegistered
	handlers := overview.Handlers()
	for operation, handler := range announcements.Handlers() {
		handlers[operation] = handler
	}
	for operation, handler := range (service.WelcomeInteractions{Authority: announcements.Authority, CommunityID: announcements.CommunityID, Native: nativeClient}).Handlers() {
		handlers[operation] = handler
	}
	if cases, ok := moderationInteractions.Handlers()[protocol.OpModerationCases]; ok {
		handlers[protocol.OpModerationCases] = cases
	}
	if moderationInteractions.EvidenceReader != nil {
		for _, operation := range []protocol.Operation{protocol.OpModerationEvidenceList, protocol.OpModerationManual} {
			if page, ok := moderationInteractions.Handlers()[operation]; ok {
				handlers[operation] = page
			}
		}
	}
	if moderationInteractions.VoiceReader != nil {
		if voice, ok := moderationInteractions.Handlers()[protocol.OpModerationVoice]; ok {
			handlers[protocol.OpModerationVoice] = voice
		}
	}
	if moderationInteractions.ManualRemovalLookup != nil && moderationInteractions.ManualFileRemovalLookup != nil &&
		moderationInteractions.ManualWarningLookup != nil && moderationInteractions.EvidenceWriter != nil {
		if evidence, ok := moderationInteractions.Handlers()[protocol.OpModerationEvidence]; ok {
			handlers[protocol.OpModerationEvidence] = evidence
		}
	}
	if music != nil && music.Store != nil && music.Authority != nil {
		for operation, handler := range music.Handlers() {
			handlers[operation] = handler
		}
	}
	if statusRegistered {
		for operation, handler := range providerStatus[0].Handlers() {
			handlers[operation] = handler
		}
	}
	return handlers
}

func runtimeRolePanelHandlers(capabilities uint64, handler service.RolePanelInteractions) map[protocol.Operation]service.InteractionHandlerSpec {
	if capabilities&botRolesCapability == 0 {
		return nil
	}
	return handler.Handlers()
}

// runtimeMusicAnnounceHandlers registers the public "started music" message only with the music interactions it reads.
func runtimeMusicAnnounceHandlers(music *service.MusicInteractions, handler service.MusicAnnouncements) map[protocol.Operation]service.InteractionHandlerSpec {
	if music == nil || music.Store == nil || music.Authority == nil {
		return nil
	}
	return handler.Handlers()
}
