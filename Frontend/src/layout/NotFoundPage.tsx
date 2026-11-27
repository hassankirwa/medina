import { Link } from "@tanstack/react-router";
import { Compass } from "lucide-react";
import { StatusScreen } from "../components/StatusScreen";
import { AuthLayout } from "./AuthLayout";

export function NotFoundPage() {
  return (
    <AuthLayout>
      <StatusScreen
        icon={Compass}
        title="Page not found"
        actions={
          <Link to="/workspace" className="btn btn-primary w-full">
            Go to your workspace
          </Link>
        }
      >
        <p>
          This address doesn't match anything in Medina. It may have moved, or the link is wrong.
        </p>
      </StatusScreen>
    </AuthLayout>
  );
}
