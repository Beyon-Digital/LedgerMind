class RunCopilotCommandHandler:
    async def handle(self, command: dict) -> dict:
        prompt = str(command.get("prompt", "")).strip()
        module = command.get("module", "general")
        suggestion = "Review outstanding items and post missing entries."
        if "invoice" in prompt.lower():
            suggestion = "Send overdue invoice reminders and reconcile recent payments."
        elif "cash" in prompt.lower():
            suggestion = "Prioritize vendor payments and monitor runway for the next 30 days."
        return {"status": "completed", "module": module, "suggestion": suggestion}
